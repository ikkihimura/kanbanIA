//! Inicio de sesión de un agente lanzado desde la app (HU-046). Dos vías, según lo que ofrece
//! cada adaptador (comprobado leyendo su código, sin ejecutarlo):
//!
//! - por ACP ([`sign_in_with_acp`]; Codex, `codex-acp` 2.5.0): `initialize` →
//!   `authenticate {methodId: "chat-gpt"}`. El adaptador abre el navegador él mismo y responde
//!   cuando termina; solo anuncia ese método sin `NO_BROWSER` en su entorno
//!   ([`codex_sign_in_env`]);
//! - por proceso ([`sign_in_with_process`]; Claude Code, `claude-agent-acp` 0.107.0): el propio
//!   adaptador con [`CLAUDE_LOGIN_ARGS`], que abre el navegador y espera; código 0 = terminado.
//!
//! En las dos: programa absoluto y argumentos explícitos (nunca un shell ni un terminal), el
//! entorno de un adaptador (nunca `KANBANIA_*`, `ANTHROPIC_*`, `CLAUDE_*` ni `OPENAI_*`), límite
//! de tiempo, cancelación y árbol de procesos propio que se termina siempre al acabar (con el
//! guardián de HU-024 en Unix si se indica: si la app muere, el inicio de sesión no queda vivo).
//!
//! **Sin el sandbox de HU-023**: iniciar sesión necesita escribir credenciales (el llavero o la
//! carpeta de Codex de la app) y no abre sesión ACP ni recibe instrucciones.
//!
//! Lo que escriba el proceso (URL con códigos, correos) no se copia nunca: en la vía por
//! proceso stdout y stderr se descartan sin leerse; en la vía ACP stderr se lee y se tira, y de
//! los mensajes del agente solo se mira si la respuesta fue un error. Los motivos son fijos
//! ([`SignInFailure`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use super::client::AcpClient;
use super::{AcpFailure, AcpLimits, AcpStop};
use crate::guard::GuardLauncher;
use crate::process::{
    CancelHandle, CancelToken, ProcessOutcome, ProcessSpec, RunningProcess, cancel_pair,
};

/// Tiempo máximo de un inicio de sesión (la persona debe completar el flujo en el navegador).
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Gracia entre el aviso y la terminación forzosa del árbol al cancelar o vencer.
pub const SIGN_IN_GRACE: Duration = Duration::from_secs(2);
/// Límite de `initialize` antes de pedir el inicio de sesión.
const INITIALIZE_LIMIT: Duration = Duration::from_secs(30);

/// Método de `codex-acp` que inicia sesión con la cuenta de ChatGPT abriendo el navegador.
pub const CODEX_CHATGPT_METHOD: &str = "chat-gpt";
/// Argumentos con los que `claude-agent-acp` ejecuta el inicio de sesión con suscripción de su
/// propia CLI (su método «Claude Subscription», de tipo terminal).
pub const CLAUDE_LOGIN_ARGS: [&str; 4] = ["--cli", "auth", "login", "--claudeai"];
/// Variable que impide a Codex abrir el navegador: se quita solo para iniciar sesión.
const NO_BROWSER: &str = "NO_BROWSER";

/// Por qué falló un inicio de sesión. Sin texto del agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFailure {
    /// No se pudo lanzar el adaptador.
    Spawn,
    /// El adaptador no respondió con ACP v1 válido a `initialize`.
    Initialize,
    /// El adaptador no anuncia el método de inicio de sesión pedido.
    MethodUnavailable,
    /// El adaptador respondió con un error: el inicio de sesión no se completó.
    Rejected,
    /// El adaptador terminó o dejó de hablar ACP durante el inicio de sesión.
    Disconnected,
    /// El proceso de inicio de sesión terminó con un código distinto de 0 o por una señal.
    Exit,
}

/// Cómo terminó.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInEnd {
    Completed,
    Cancelled,
    TimedOut,
    Failed(SignInFailure),
}

/// Qué lanzar para iniciar sesión.
#[derive(Debug, Clone)]
pub struct SignInSpec {
    /// Ruta absoluta del adaptador.
    pub program: PathBuf,
    /// **Solo pruebas**: argumentos antes de los del inicio de sesión (el escenario del agente
    /// falso). La app no pasa ninguno.
    pub args: Vec<OsString>,
    /// Carpeta de trabajo: absoluta y existente (ver [`SignInWorkdir`]).
    pub cwd: PathBuf,
    /// Variables propias del agente (Codex: [`codex_sign_in_env`]) y el `PATH` con node.
    pub extra_env: Vec<(OsString, OsString)>,
    /// Tiempo máximo ([`SIGN_IN_LIMIT`]; las pruebas lo acortan).
    pub limit: Duration,
    pub grace: Duration,
    /// Guardián de HU-024 (Unix).
    pub guard: Option<GuardLauncher>,
}

/// Entorno de Codex para iniciar sesión: el de una ejecución (`super::codex_env`: carpeta
/// propia, carpeta personal propia, `CODEX_CONFIG`…) **sin `NO_BROWSER`**, porque `codex-acp`
/// solo anuncia `chat-gpt` si puede abrir el navegador. Solo para esto: una ejecución y
/// «Comprobar adaptador» siguen llevándola.
pub fn codex_sign_in_env(codex_home: &Path) -> Vec<(OsString, OsString)> {
    super::codex_env(codex_home)
        .into_iter()
        .filter(|(name, _)| name != NO_BROWSER)
        .collect()
}

/// Inicio de sesión por ACP: `initialize` y `authenticate {methodId}`; espera hasta que el
/// agente responda, se cancele o venza el límite, y termina el árbol.
pub async fn sign_in_with_acp(
    spec: SignInSpec,
    method_id: &str,
    mut cancel: CancelToken,
) -> SignInEnd {
    let process_spec = ProcessSpec {
        program: spec.program,
        args: spec.args,
        cwd: spec.cwd,
        extra_env: spec.extra_env,
        timeout: spec.limit,
        grace: spec.grace,
        guard: spec.guard,
        secret_env: None,
    };
    // Sin registro: stderr del adaptador se lee y se descarta.
    let Ok((process, io)) = RunningProcess::spawn_protocol_unlogged(process_spec) else {
        return SignInEnd::Failed(SignInFailure::Spawn);
    };
    let limits = AcpLimits {
        request_timeout: INITIALIZE_LIMIT.min(spec.limit),
        ..AcpLimits::default()
    };
    let deadline = process.deadline();
    let mut client = AcpClient::new(io, limits, None);
    let end = match client.initialize(&mut cancel, deadline).await {
        Err(stop) => end_of(stop, SignInFailure::Initialize),
        Ok(declared) if !declared.auth_method_ids.iter().any(|id| id == method_id) => {
            SignInEnd::Failed(SignInFailure::MethodUnavailable)
        }
        Ok(_) => match client.authenticate(method_id, &mut cancel, deadline).await {
            Ok(()) => SignInEnd::Completed,
            Err(stop) => end_of(stop, SignInFailure::Disconnected),
        },
    };
    client.close_input();
    drop(client);
    // Siempre se termina el árbol (también el navegador no: lo abre el sistema, fuera de él).
    let _ = process.close(Duration::ZERO).await;
    end
}

fn end_of(stop: AcpStop, otherwise: SignInFailure) -> SignInEnd {
    match stop {
        AcpStop::Cancelled => SignInEnd::Cancelled,
        AcpStop::TimedOut => SignInEnd::TimedOut,
        AcpStop::Failed(AcpFailure::AuthRequired) => SignInEnd::Failed(SignInFailure::Rejected),
        AcpStop::Failed(_) | AcpStop::CostLimitReached => SignInEnd::Failed(otherwise),
    }
}

/// Inicio de sesión por proceso: lanza `program` con `spec.args` + `login_args`, sin entrada y
/// con la salida descartada, y espera a que termine: código 0 → terminado. Al cancelar o vencer
/// el límite termina el árbol.
pub async fn sign_in_with_process(
    spec: SignInSpec,
    login_args: &[&str],
    cancel: CancelToken,
) -> SignInEnd {
    let mut args = spec.args;
    args.extend(login_args.iter().map(OsString::from));
    let process_spec = ProcessSpec {
        program: spec.program,
        args,
        cwd: spec.cwd,
        extra_env: spec.extra_env,
        timeout: spec.limit,
        grace: spec.grace,
        guard: spec.guard,
        secret_env: None,
    };
    let Ok(process) = RunningProcess::spawn_discarded(process_spec) else {
        return SignInEnd::Failed(SignInFailure::Spawn);
    };
    let (report, _) = process.wait(cancel).await;
    match report.outcome {
        ProcessOutcome::Exited { code: 0 } => SignInEnd::Completed,
        ProcessOutcome::Cancelled => SignInEnd::Cancelled,
        ProcessOutcome::TimedOut => SignInEnd::TimedOut,
        _ => SignInEnd::Failed(SignInFailure::Exit),
    }
}

/// Un solo inicio de sesión a la vez en el proceso de la app, cancelable desde fuera.
#[derive(Debug, Default)]
pub struct SignInGate {
    /// Lo tiene quien inicia sesión mientras dura.
    busy: tokio::sync::Mutex<()>,
    cancel: Mutex<Option<CancelHandle>>,
}

/// Turno de un inicio de sesión: al soltarlo, la puerta queda libre.
#[derive(Debug)]
pub struct SignInPermit<'a> {
    gate: &'a SignInGate,
    token: CancelToken,
    _busy: tokio::sync::MutexGuard<'a, ()>,
}

impl SignInGate {
    /// Toma el turno; `None` si ya hay un inicio de sesión en curso.
    pub fn begin(&self) -> Option<SignInPermit<'_>> {
        let busy = self.busy.try_lock().ok()?;
        let (handle, token) = cancel_pair();
        if let Ok(mut cancel) = self.cancel.lock() {
            *cancel = Some(handle);
        }
        Some(SignInPermit {
            gate: self,
            token,
            _busy: busy,
        })
    }

    /// Pide cancelar el inicio de sesión en curso. `false` si no había ninguno.
    pub fn cancel(&self) -> bool {
        match self.cancel.lock() {
            Ok(cancel) => cancel.as_ref().is_some_and(|handle| {
                handle.cancel();
                true
            }),
            Err(_) => false,
        }
    }

    /// Cancela y espera como mucho `limit` a que termine (al salir la app: el árbol del inicio
    /// de sesión se mata antes de cerrar). `true` si no queda ninguno en curso.
    pub async fn cancel_and_wait(&self, limit: Duration) -> bool {
        self.cancel();
        tokio::time::timeout(limit, self.busy.lock()).await.is_ok()
    }
}

impl SignInPermit<'_> {
    /// Lado que escucha la cancelación de este inicio de sesión.
    pub fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

impl Drop for SignInPermit<'_> {
    fn drop(&mut self) {
        if let Ok(mut cancel) = self.gate.cancel.lock() {
            *cancel = None;
        }
    }
}

/// Nombre, dentro de los datos de la app, de la carpeta que contiene las carpetas de trabajo
/// de las comprobaciones y los inicios de sesión. Está en la lista de entradas de los datos que
/// se niegan a los agentes ([`super::confine`]).
pub const CONNECTION_WORK_DIR: &str = "connection-work";

/// Carpeta de trabajo nueva, vacía y privada (0700 en Unix) para una comprobación o un inicio
/// de sesión, dentro de `<data_dir>/connection-work`. Nunca en la carpeta temporal compartida:
/// ahí un agente (o lo que ejecute un comando aprobado) puede escribir, y un adaptador lanzado
/// sin sandbox podría cargar configuración de proyecto plantada en esa carpeta o en sus
/// carpetas padre (`.claude/settings.json`, `.codex`, `.git`…). Los datos de la app se niegan
/// a los agentes (HU-023). Se borra al soltarla (sin seguir enlaces).
#[derive(Debug)]
pub struct SignInWorkdir(PathBuf);

impl SignInWorkdir {
    /// E/S bloqueante y breve. `data_dir`: los datos de la app (deben existir).
    pub fn create(data_dir: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = dunce::canonicalize(data_dir)?.join(CONNECTION_WORK_DIR);
        private_dir().create(&base).or_else(|error| {
            // Ya existe: debe ser una carpeta real (no un enlace plantado).
            let real = std::fs::symlink_metadata(&base).is_ok_and(|meta| meta.is_dir());
            if error.kind() == std::io::ErrorKind::AlreadyExists && real {
                Ok(())
            } else {
                Err(error)
            }
        })?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        for _ in 0..8 {
            let path = base.join(format!(
                "kanbania-sign-in-{}-{nanos}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            // `create` falla si ya existe: nunca se reutiliza una carpeta ajena.
            match private_dir().create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::other("sin carpeta de trabajo"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// Creador de carpetas privadas (0700 en Unix).
fn private_dir() -> std::fs::DirBuilder {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
}

impl Drop for SignInWorkdir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codex_sign_in_environment_only_drops_no_browser() {
        let home = std::env::temp_dir().join("codex-home");
        let run = super::super::codex_env(&home);
        let sign_in = codex_sign_in_env(&home);
        assert!(run.iter().any(|(name, _)| name == NO_BROWSER));
        assert!(!sign_in.iter().any(|(name, _)| name == NO_BROWSER));
        let rest: Vec<_> = run
            .into_iter()
            .filter(|(name, _)| name != NO_BROWSER)
            .collect();
        assert_eq!(sign_in, rest);
        for (name, _) in &sign_in {
            assert!(!crate::is_adapter_forbidden(name), "{name:?}");
        }
    }

    #[tokio::test]
    async fn only_one_sign_in_at_a_time_and_it_can_be_cancelled() {
        let gate = SignInGate::default();
        assert!(!gate.cancel());
        let permit = gate.begin().unwrap();
        assert!(gate.begin().is_none());
        let token = permit.token();
        assert!(!token.is_cancelled());
        assert!(gate.cancel());
        assert!(token.is_cancelled());
        // Mientras dura, esperar vence; al soltar el turno, la puerta queda libre.
        assert!(!gate.cancel_and_wait(Duration::from_millis(20)).await);
        drop(permit);
        assert!(gate.cancel_and_wait(Duration::from_millis(20)).await);
        assert!(!gate.cancel());
        let again = gate.begin().unwrap();
        assert!(!again.token().is_cancelled());
    }

    #[test]
    fn the_workdir_is_new_private_and_removed() {
        let data = tempfile::tempdir().unwrap();
        let first = SignInWorkdir::create(data.path()).unwrap();
        let second = SignInWorkdir::create(data.path()).unwrap();
        assert_ne!(first.path(), second.path());
        // Dentro de los datos de la app, nunca en la carpeta temporal compartida.
        let parent = dunce::canonicalize(data.path())
            .unwrap()
            .join(CONNECTION_WORK_DIR);
        assert_eq!(first.path().parent(), Some(parent.as_path()));
        // Un enlace plantado con ese nombre no se sigue.
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), other.path().join(CONNECTION_WORK_DIR))
                .unwrap();
            assert!(SignInWorkdir::create(other.path()).is_err());
            assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
        }
        assert!(first.path().is_absolute() && first.path().is_dir());
        assert_eq!(std::fs::read_dir(first.path()).unwrap().count(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(first.path())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        let path = first.path().to_path_buf();
        drop(first);
        assert!(!path.exists());
    }
}
