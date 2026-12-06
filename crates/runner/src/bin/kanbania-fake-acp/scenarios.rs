//! Agente ACP v1 **falso, solo para pruebas** de contrato (HU-019). No es un agente ni hace
//! trabajo: responde lo justo para ejercitar el cliente. Lo ejecuta el bin `kanbania-fake-acp`
//! (`kanbania-fake-acp <escenario> [--pids <archivo>] [--log <archivo>] [--prompt-file
//! <archivo>]`); la app nunca lo lanza. Con `--log` anota cada método recibido (una línea
//! por mensaje; `respuesta` para las respuestas) y sus comprobaciones (`ok:`/`mal:`); con
//! `--prompt-file`, guarda el texto exacto del prompt recibido.
//!
//! Comprueba lo que debe recibir y, si no es así, termina con [`WRONG_INPUT_EXIT`] (o escribe
//! en stderr) para que la prueba falle de forma visible: `cwd` absoluto y existente,
//! `mcpServers` vacío, el `_meta` que aísla la configuración de Claude Code
//! ([`kanbania_runner::acp::claude_code_isolation_meta`]), modo `default`, un bloque `text` no vacío, permisos respondidos con
//! `reject_once` (o `cancelled` sin esa opción) y `-32601` a peticiones que el cliente no
//! ofrece. Con una variable `KANBANIA_*`, `ANTHROPIC_*` o `CLAUDE_*` en su entorno termina con
//! [`FORBIDDEN_ENV_EXIT`]. Excepción (HU-039): `ANTHROPIC_API_KEY` solo junto al argumento
//! `--hide-claude-auth` (Claude Code con clave de API) y nunca en la variante Codex; una sin la
//! otra también termina con error; lo mismo `CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1`, exigida con la
//! clave y prohibida sin ella (`subprocess_env_scrub: sí|no`). Anota `ANTHROPIC_API_KEY: presente|ausente` y
//! `hide_claude_auth: sí|no` en `--log` (nunca el valor). `leak_key` escribe la clave en stderr,
//! un mensaje, un pensamiento, una herramienta, un plan y una petición de permiso.
//!
//! Escenarios: `ok`, `permission`, `disconnect`, `malformed`, `oversize`, `bad_response`,
//! `no_modes`, `version2`, `auth`, `set_mode_error`, `cancel`, `ignore_cancel`, `refusal`,
//! `max_tokens`, `cancelled_unasked`, `cancelled_after_cancelled_answer`, `mode_change`, `config_mode_change`, `flood`, `child`,
//! `slow_init`, `hang_init`, `permission_on_cancel`, `unknown_id`, `other_session`,
//! `mode_no_session`, `auth_other_error`, `approval`, `approval_withdraw`, `read_app_data`,
//! `subagents`, `usage`, `cost_limit`, `cost_limit_error`, `cost_limit_max_turns`,
//! `cost_in_negotiation`, `usage_burst`, `approval_cost_limit` (HU-038; `--hold <archivo>`),
//! `approval_race` (HU-038; `--trigger <archivo>`).
//!
//! HU-048 (varios turnos en una sesión): cada `session/prompt` cuenta un turno y se anota en
//! `--log` como `turno <n>: sesión <sessionId>: <texto en una línea>`. `turns` responde a cada
//! turno con un mensaje, un coste **acumulado** de 0,60 USD por turno (no en la variante Codex)
//! y tokens **del turno** en la respuesta (100 de entrada, 20 de salida, 5 + 1 de caché), como
//! los adaptadores reales. `turn_hang` termina el primer turno y en los siguientes no responde
//! hasta `session/cancel`. `turn_approval` termina el primer turno y en los siguientes pide
//! permiso como `approval`. `turn_late_cost` termina el turno y **después** informa 1,50 USD.
//! `turn_cost_drop` informa 0,80 USD en el primer turno, 0,30 (menos) en el segundo y 1,20 en
//! los siguientes.
//! `turn_exit` termina el turno y sale. `idle_permission` termina el turno y después pide un
//! permiso (la app debe responder `cancelled`; anota `ok:`/`mal:`).
//!
//! HU-038: si `session/new` trae `_meta.claudeCode.options.maxBudgetUsd` (número positivo; la
//! única clave admitida además del aislamiento y `agents`), lo anota en `--log` como
//! `maxBudgetUsd: <valor>`. `usage` informa coste creciente en USD (no en la variante Codex),
//! uno en otra moneda y tokens en la respuesta al prompt; `cost_limit` informa 1,50 USD y no
//! responde a la cancelación.
//!
//! Variante **tipo Codex** (HU-021): se activa sola si el entorno trae `CODEX_HOME` (lo fija el
//! supervisor para Codex). Comprueba el entorno de Codex (`CODEX_HOME` carpeta absoluta,
//! `HOME` = `<CODEX_HOME>/home` (y `USERPROFILE` en Windows), `INITIAL_AGENT_MODE=read-only`,
//! `NO_BROWSER=1`, `CODEX_CONFIG` = el de la app (con `remote_plugin: false`) y ninguna de
//! `OPENAI_*`, `CODEX_API_KEY`, `CODEX_PATH`, `MODEL_PROVIDER`, `DEFAULT_AUTH_REQUEST`,
//! `APP_SERVER_LOGS`; si no, [`FORBIDDEN_ENV_EXIT`]) y anota en `--log` `entorno: <nombres>` y
//! `codex_home: <valor>`. Sin `_meta` en `session/new`; modos de Codex (`read-only`, `agent`,
//! `agent-full-access`…) con `read-only` obligatorio; `models.currentModelId`; opciones de
//! permiso de Codex (`allow_for_session`, `decline`, `cancel`…): rechazar con `cancel` (o
//! `cancelled`) **aborta el turno** con `stopReason: cancelled`, como `codex-acp`. Escenarios
//! propios: `edit_reject` (edición: solo `cancel` para rechazar) y `permissions_turn` (permisos
//! adicionales: `allow_once` solo para todo el turno). La variante Claude falla si recibe
//! variables de Codex. Al arrancar anota `arranque` en `--log`.
//!
//! Codex con **modelo local** (HU-037): si `CODEX_CONFIG` trae `model_provider`, debe ser
//! exactamente el proveedor de la app (`kanbania-local`, `wire_api = "responses"`, URL `http://`
//! de loopback, sin `env_key`, `http_headers` ni `requires_openai_auth`), con `model`, un
//! `config.toml` en `CODEX_HOME` con el mismo proveedor y sin `auth.json`; anota
//! `modelo_local: <modelo> en <url>`. El resto de la configuración, igual que Codex. Las
//! variables de proxy solo se admiten con `CODEX_HOME` = `…/codex-local-home` y entonces deben
//! ser exactamente el agujero negro de la app (anota `proxy: agujero negro salvo loopback`).
//!
//! Asistente de conexión (HU-046):
//! - `auth_status_ok`, `auth_status_none` y `auth_status_error` anuncian
//!   `agentCapabilities.auth.status` y responden a `auth/status` con `authenticated` (más una
//!   cuenta con correo y etiqueta que nunca deben salir del runner), `unauthenticated` o un
//!   error. Los demás escenarios no anuncian la capacidad y anotan `mal: auth/status sin
//!   capacidad` si la reciben.
//! - Variante Codex, `sign_in_ok`, `sign_in_hang`, `sign_in_rejected` y `sign_in_no_method`:
//!   exigen que **no** haya `NO_BROWSER` (el resto de escenarios lo exigen) y, como `codex-acp`,
//!   solo anuncian `chat-gpt` sin esa variable. `authenticate {methodId:"chat-gpt"}`: `ok` crea
//!   `auth.json` en `CODEX_HOME` y responde; `hang` no responde nunca; `rejected` responde con
//!   error. Escriben una URL con código y un correo en stderr y en una notificación.
//! - Proceso de inicio de sesión (como `claude-agent-acp --cli auth login --claudeai`):
//!   `login_ok` (sale con 0), `login_fail` (sale con 3) y `login_hang` (no termina). Exigen
//!   exactamente esos argumentos al final, la entrada cerrada y ninguna variable de Codex;
//!   escriben la misma URL y correo en stdout y stderr.
//!
//! `approval` (HU-020) pide permiso para `touch nota.txt` y espera la respuesta tanto como
//! haga falta (también durante una cancelación); anota el resultado en `--log`
//! (`permiso: <optionId>` o `permiso: cancelled`) y, solo si se permitió, crea `nota.txt` en
//! su carpeta (el efecto de la acción). `approval_withdraw` pide permiso y lo retira en seguida
//! con `$/cancel_request`; espera el error -32800.
//!
//! `subagents` (HU-030) imita a `claude-agent-acp` con dos subagentes en paralelo: el
//! coordinador lanza dos llamadas `Agent` (`_meta.claudeCode.toolName`), la actividad de cada
//! subagente llega intercalada con `_meta.claudeCode.parentToolUseId`, uno pide permiso (y el
//! escenario espera la respuesta, como `approval`) y los dos terminan. También envía una
//! herramienta con un padre desconocido. `subagents_unattributed` envía el mismo `_meta` sin
//! permisos, para comprobar que un perfil sin atribución no crea subagentes. Si la app definió
//! subagentes en `session/new` (HU-031: `_meta.claudeCode.options.agents`, que se valida y se
//! anota en `--log` como `subagentes: nombre=descripción | …`), `subagents` los usa como tipos.

use std::io::{BufRead, Write};
use std::time::Duration;

use serde_json::{Value, json};

/// Correo ficticio que envía `_auth/status_update` (como el adaptador real): nunca debe
/// aparecer en la salida del intento.
const FAKE_EMAIL: &str = "persona.ficticia@example.invalid";
// Textos que nunca deben llegar a la salida (pensamiento, entrada y contenido de herramientas,
// `_meta`): PENSAMIENTO-SECRETO, ENTRADA-SECRETA, CONTENIDO-SECRETO, META-SECRETO (la prueba
// `tests/acp.rs` los busca; si cambian aquí, cámbialos allí).
/// Identificador de la sesión falsa.
const SESSION_ID: &str = "sesion-falsa-1";
/// Salida cuando el cliente envió algo inesperado.
const WRONG_INPUT_EXIT: i32 = 7;
/// Salida cuando el entorno trae una variable prohibida.
const FORBIDDEN_ENV_EXIT: i32 = 8;
/// Argumento interno del hijo del escenario `child`.
const SLEEP_CHILD: &str = "sleep-child";

const USAGE: &str = "uso: kanbania-fake-acp <escenario> [--pids <archivo>] [--log <archivo>] [--prompt-file <archivo>]";
const FORBIDDEN_PREFIXES: [&str; 4] = ["KANBANIA_", "ANTHROPIC_", "CLAUDE_", "OPENAI_"];
const FORBIDDEN_NAMES: [&str; 5] = [
    "CODEX_API_KEY",
    "CODEX_PATH",
    "MODEL_PROVIDER",
    "DEFAULT_AUTH_REQUEST",
    "APP_SERVER_LOGS",
];
/// Variables que solo debe recibir la variante Codex.
const CODEX_ONLY: [&str; 4] = [
    "CODEX_HOME",
    "INITIAL_AGENT_MODE",
    "NO_BROWSER",
    "CODEX_CONFIG",
];
/// HU-039: opción del adaptador real que impide pagar con una suscripción.
const HIDE_CLAUDE_AUTH: &str = "--hide-claude-auth";
/// HU-039: variable de la clave de API de Anthropic.
const API_KEY_VAR: &str = "ANTHROPIC_API_KEY";
/// HU-039: la única `CLAUDE_*` admitida, y solo con la clave (valor `1`).
const SCRUB_VAR: &str = "CLAUDE_CODE_SUBPROCESS_ENV_SCRUB";
/// HU-046: lo que escribe un inicio de sesión (URL con código, cuenta): nunca debe salir del
/// runner. Si cambia aquí, cámbialo en `tests/connection.rs`.
const LOGIN_SECRET: &str = "https://example.invalid/oauth?code=CODIGO-SECRETO";
/// HU-046: etiqueta de la cuenta en `auth/status`.
const ACCOUNT_LABEL: &str = "CUENTA-SECRETA";
/// HU-046: argumentos del inicio de sesión de Claude Code.
const LOGIN_ARGS: [&str; 4] = ["--cli", "auth", "login", "--claudeai"];
/// Modelo que declara la variante Codex.
const CODEX_MODEL: &str = "gpt-falso-1[medium]";

/// Modelo local de `CODEX_CONFIG` (HU-037), si lo hay.
fn local_model_name() -> Option<String> {
    let config: Value = serde_json::from_str(&std::env::var("CODEX_CONFIG").ok()?).ok()?;
    config["model"].as_str().map(str::to_owned)
}

/// Ejecuta el escenario y devuelve el código de salida.
pub fn run(args: &[String]) -> i32 {
    let Some((scenario, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return 2;
    };
    if scenario == SLEEP_CHILD {
        std::thread::sleep(Duration::from_secs(600));
        return 0;
    }
    // HU-039: `ANTHROPIC_API_KEY` solo se admite con `--hide-claude-auth` (Claude Code con
    // clave de API); cualquier otra `ANTHROPIC_*`, nunca.
    let hide_claude_auth = rest.iter().any(|arg| arg == HIDE_CLAUDE_AUTH);
    if let Some((name, _)) = std::env::vars_os().find(|(name, _)| {
        let name = name.to_string_lossy().to_ascii_uppercase();
        let allowed_key = hide_claude_auth && (name == API_KEY_VAR || name == SCRUB_VAR);
        !allowed_key
            && (FORBIDDEN_PREFIXES.iter().any(|p| name.starts_with(p))
                || FORBIDDEN_NAMES.contains(&name.as_str()))
    }) {
        eprintln!(
            "FAKE: variable prohibida en el entorno: {}",
            name.to_string_lossy()
        );
        return FORBIDDEN_ENV_EXIT;
    }
    let option = |name: &str| {
        rest.windows(2)
            .find(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
    };
    if scenario.starts_with("login_") {
        return login_process(scenario, rest, option("--log"));
    }
    let codex = std::env::var_os("CODEX_HOME").is_some();
    let mut fake = Fake {
        scenario: scenario.clone(),
        lines: std::io::stdin().lock().lines(),
        pids: option("--pids"),
        log: option("--log"),
        prompt_file: option("--prompt-file"),
        hold: option("--hold"),
        trigger: option("--trigger"),
        codex,
        subagents: Vec::new(),
        hide_claude_auth,
        turn: 0,
    };
    fake.note("arranque");
    if let Err(problem) = fake.check_flavor_env() {
        eprintln!("FAKE: entorno inesperado: {problem}");
        return FORBIDDEN_ENV_EXIT;
    }
    fake.serve()
}

/// HU-046: proceso de inicio de sesión falso (no habla ACP). Comprueba lo que recibe y escribe
/// en stdout y stderr lo que nunca debe salir del runner.
fn login_process(scenario: &str, rest: &[String], log: Option<String>) -> i32 {
    let note = |text: &str| {
        if let Some(path) = &log
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(file, "{text}");
        }
    };
    note("arranque");
    if let Some(name) = CODEX_ONLY
        .iter()
        .find(|name| std::env::var_os(name).is_some())
    {
        eprintln!("FAKE: {name} en el inicio de sesión de Claude Code");
        return FORBIDDEN_ENV_EXIT;
    }
    if !rest.ends_with(&LOGIN_ARGS.map(str::to_owned)) {
        eprintln!("FAKE: argumentos de inicio de sesión inesperados");
        return WRONG_INPUT_EXIT;
    }
    note(&format!("argumentos: {}", LOGIN_ARGS.join(" ")));
    // Entrada cerrada: leer termina en seguida y sin datos.
    let mut input = String::new();
    if !matches!(std::io::stdin().lock().read_line(&mut input), Ok(0)) {
        eprintln!("FAKE: la entrada no está cerrada");
        return WRONG_INPUT_EXIT;
    }
    note("entrada: cerrada");
    println!("Abre {LOGIN_SECRET} para iniciar sesión como {FAKE_EMAIL}");
    eprintln!("Abre {LOGIN_SECRET} para iniciar sesión como {FAKE_EMAIL}");
    match scenario {
        "login_ok" => {
            note("fin: 0");
            0
        }
        "login_fail" => 3,
        "login_hang" => {
            note("esperando");
            std::thread::sleep(Duration::from_secs(600));
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

struct Fake {
    scenario: String,
    lines: std::io::Lines<std::io::StdinLock<'static>>,
    pids: Option<String>,
    log: Option<String>,
    prompt_file: Option<String>,
    /// `approval_cost_limit` (HU-038): no responde a la cancelación hasta que exista este
    /// archivo.
    hold: Option<String>,
    /// `approval_race` (HU-038): no informa el coste hasta que exista este archivo.
    trigger: Option<String>,
    /// Variante tipo Codex (ver la documentación del módulo).
    codex: bool,
    /// Subagentes que la app definió en `session/new` (HU-031), por nombre.
    subagents: Vec<String>,
    /// HU-039: se lanzó con `--hide-claude-auth` (Claude Code con clave de API).
    hide_claude_auth: bool,
    /// HU-048: `session/prompt` recibidos en esta sesión.
    turn: u32,
}

impl Fake {
    fn is(&self, scenario: &str) -> bool {
        self.scenario == scenario
    }

    /// Modo obligatorio de la variante.
    fn required_mode(&self) -> &'static str {
        if self.codex { "read-only" } else { "default" }
    }

    /// Modo al que «se escapa» la variante en `mode_change`/`config_mode_change`.
    fn escape_mode(&self, config: bool) -> &'static str {
        match (self.codex, config) {
            (true, false) => "agent-full-access",
            (true, true) => "agent",
            (false, false) => "bypassPermissions",
            (false, true) => "acceptEdits",
        }
    }

    /// Entorno propio de cada variante (además de la lista común de adaptadores).
    fn check_flavor_env(&self) -> Result<(), String> {
        let var = |name: &str| std::env::var(name).ok();
        // HU-039: la clave y `--hide-claude-auth` van juntas y solo con la variante Claude.
        let key = std::env::var_os(API_KEY_VAR).is_some();
        if key != self.hide_claude_auth {
            return Err("ANTHROPIC_API_KEY y --hide-claude-auth deben ir juntas".into());
        }
        if self.codex && key {
            return Err("ANTHROPIC_API_KEY en Codex".into());
        }
        let scrub = std::env::var_os(SCRUB_VAR);
        if scrub.is_some() != key || scrub.as_ref().is_some_and(|value| value != "1") {
            return Err("CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1 solo y siempre con la clave".into());
        }
        self.note(if scrub.is_some() {
            "subprocess_env_scrub: sí"
        } else {
            "subprocess_env_scrub: no"
        });
        self.note(if key {
            "ANTHROPIC_API_KEY: presente"
        } else {
            "ANTHROPIC_API_KEY: ausente"
        });
        self.note(if self.hide_claude_auth {
            "hide_claude_auth: sí"
        } else {
            "hide_claude_auth: no"
        });
        // HU-037: las variables de proxy solo las recibe Codex con modelo local.
        let local_home = var("CODEX_HOME").is_some_and(|h| h.ends_with("codex-local-home"));
        let proxies: Vec<(String, String)> = std::env::vars()
            .filter(|(name, _)| name.to_ascii_lowercase().contains("proxy"))
            .collect();
        if !local_home && !proxies.is_empty() {
            return Err("variables de proxy fuera de Codex con modelo local".into());
        }
        if !self.codex {
            return match CODEX_ONLY
                .iter()
                .find(|name| std::env::var_os(name).is_some())
            {
                Some(name) => Err(format!("{name} fuera de Codex")),
                None => Ok(()),
            };
        }
        if local_home {
            // En Windows los nombres no distinguen mayúsculas (`HTTPS_PROXY` y `https_proxy`
            // son la misma variable): se comparan los nombres en minúsculas sin repetidos.
            let mut names: Vec<String> = proxies
                .iter()
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect();
            names.sort();
            names.dedup();
            let blackhole = names == ["all_proxy", "http_proxy", "https_proxy", "no_proxy"]
                && proxies
                    .iter()
                    .all(|(name, value)| match name.to_ascii_lowercase().as_str() {
                        "no_proxy" => value == "127.0.0.1,localhost,::1",
                        "https_proxy" | "http_proxy" | "all_proxy" => value == "http://127.0.0.1:9",
                        _ => false,
                    });
            if !blackhole {
                return Err("variables de proxy del modelo local".into());
            }
            self.note("proxy: agujero negro salvo loopback");
        }
        let mut names: Vec<String> = std::env::vars_os()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        self.note(&format!("entorno: {}", names.join(",")));
        let home = var("CODEX_HOME").unwrap_or_default();
        self.note(&format!("codex_home: {home}"));
        if !std::path::Path::new(&home).is_absolute() || !std::path::Path::new(&home).is_dir() {
            return Err("CODEX_HOME no es una carpeta absoluta".into());
        }
        // Carpeta personal propia dentro de `CODEX_HOME`, nunca la del usuario.
        let personal = std::path::Path::new(&home).join("home");
        let personal_text = personal.to_string_lossy().into_owned();
        self.note(&format!("home: {}", var("HOME").unwrap_or_default()));
        if var("HOME").as_deref() != Some(personal_text.as_str()) || !personal.is_dir() {
            return Err("HOME no es la carpeta personal de Codex".into());
        }
        if cfg!(windows) && var("USERPROFILE").as_deref() != Some(personal_text.as_str()) {
            return Err("USERPROFILE no es la carpeta personal de Codex".into());
        }
        if var("INITIAL_AGENT_MODE").as_deref() != Some("read-only") {
            return Err("INITIAL_AGENT_MODE".into());
        }
        // HU-046: solo para iniciar sesión se lanza sin `NO_BROWSER`.
        if self.scenario.starts_with("sign_in") {
            if std::env::var_os("NO_BROWSER").is_some() {
                return Err("NO_BROWSER al iniciar sesión".into());
            }
            self.note("NO_BROWSER: ausente");
        } else if var("NO_BROWSER").as_deref() != Some("1") {
            return Err("NO_BROWSER".into());
        }
        let config = var("CODEX_CONFIG")
            .and_then(|c| serde_json::from_str::<Value>(&c).ok())
            .unwrap_or(Value::Null);
        let expected: Value =
            serde_json::from_str(kanbania_runner::acp::CODEX_CONFIG).unwrap_or(Value::Null);
        // HU-023: en una ejecución lleva además el perfil de permisos de la app (datos
        // denegados, `cwd` = worktree legible); al comprobar el adaptador, no.
        let mut base = config.clone();
        let permissions = base
            .as_object_mut()
            .map(|m| (m.remove("default_permissions"), m.remove("permissions")));
        // HU-037: proveedor del modelo local (las tres claves juntas o ninguna).
        let local = base.as_object_mut().map(|m| {
            (
                m.remove("model_provider"),
                m.remove("model_providers"),
                m.remove("model"),
                m.remove("check_for_update_on_startup"),
                m.remove("cli_auth_credentials_store"),
            )
        });
        match local {
            Some((None, None, None, None, None)) | None => {}
            Some((Some(provider), Some(providers), Some(model), Some(updates), Some(store)))
                if updates == false && store == "file" =>
            {
                self.check_local_model(&home, &provider, &providers, &model)?;
            }
            Some(_) => return Err("CODEX_CONFIG (modelo local incompleto)".into()),
        }
        if config.is_null()
            || base != expected
            || config["features"]["remote_plugin"] != false
            // HU-030: sin subagentes de Codex.
            || config["features"]["multi_agent"] != false
        {
            return Err("CODEX_CONFIG".into());
        }
        // Las dos claves juntas o ninguna (ninguna solo al comprobar el adaptador: en
        // `session/new` se exige el perfil).
        let permissions = match permissions {
            Some((None, None)) | None => None,
            Some((Some(name), Some(profiles))) => Some((name, profiles)),
            Some(_) => return Err("CODEX_CONFIG (perfil de permisos incompleto)".into()),
        };
        if let Some((name, profiles)) = permissions {
            let cwd = std::env::current_dir()
                .ok()
                .and_then(|d| dunce::canonicalize(d).ok())
                .and_then(|d| d.to_str().map(str::to_owned))
                .unwrap_or_default();
            let profile = &profiles[name.as_str().unwrap_or_default()];
            // HU-023: todo denegado, la base entre lo denegado y ningún antecesor del `cwd`
            // (el modelo creería que su carpeta tampoco es legible).
            let root = std::path::Path::new(&cwd).ancestors().nth(3);
            let required: Vec<String> = [
                "kanbania.sqlite3",
                "service.json",
                "backups",
                "runs",
                "codex-home",
                "codex-local-home",
            ]
            .iter()
            .filter_map(|name| root.map(|r| r.join(name)))
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();
            let filesystem = profile["filesystem"].as_object();
            let well_formed = filesystem.is_some_and(|f| {
                required.len() == 6
                    && required
                        .iter()
                        .all(|p| f.get(p).is_some_and(|a| a == "deny"))
                    && f.iter().all(|(path, access)| {
                        access == "deny" && !std::path::Path::new(&cwd).starts_with(path)
                    })
            });
            if profile["extends"] != ":read-only" || !well_formed {
                return Err("CODEX_CONFIG (perfil de permisos)".into());
            }
            self.note(&format!(
                "perfil: {} rutas negadas",
                filesystem.map_or(0, serde_json::Map::len)
            ));
        }
        Ok(())
    }

    /// HU-037: el proveedor del modelo local que fija la app, y su `config.toml`.
    fn check_local_model(
        &self,
        home: &str,
        provider: &Value,
        providers: &Value,
        model: &Value,
    ) -> Result<(), String> {
        let entry = &providers["kanbania-local"];
        let url = entry["base_url"].as_str().unwrap_or_default();
        let loopback = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
            .iter()
            .any(|prefix| url.starts_with(prefix));
        let well_formed = provider == "kanbania-local"
            && providers.as_object().is_some_and(|m| m.len() == 1)
            && entry.as_object().is_some_and(|m| m.len() == 3)
            && entry["name"].is_string()
            && entry["wire_api"] == "responses"
            && loopback
            && model.as_str().is_some_and(|m| !m.is_empty());
        if !well_formed {
            return Err("CODEX_CONFIG (proveedor del modelo local)".into());
        }
        let home = std::path::Path::new(home);
        if home.join("auth.json").exists() {
            return Err("auth.json en la carpeta del modelo local".into());
        }
        let toml = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
        let model = model.as_str().unwrap_or_default();
        let matches = toml.contains("model_provider = \"kanbania-local\"")
            && toml.contains(&format!("model = \"{model}\""))
            && toml.contains(&format!("base_url = \"{url}\""))
            && toml.contains("wire_api = \"responses\"")
            && toml.contains("check_for_update_on_startup = false")
            && toml.contains("cli_auth_credentials_store = \"file\"")
            && !toml.contains("env_key")
            && !toml.contains("requires_openai_auth");
        if !matches {
            return Err("config.toml del modelo local".into());
        }
        self.note(&format!("modelo_local: {model} en {url}"));
        Ok(())
    }

    fn serve(&mut self) -> i32 {
        loop {
            let Some(message) = self.recv() else {
                return self.on_eof();
            };
            let method = message.get("method").and_then(Value::as_str);
            let id = message.get("id").cloned();
            let exit = match (method, id) {
                (Some("initialize"), Some(id)) => self.initialize(&id),
                (Some("session/new"), Some(id)) => self.session_new(&id, &message),
                (Some("session/set_mode"), Some(id)) => self.set_mode(&id, &message),
                (Some("session/prompt"), Some(id)) => self.prompt(&id, &message),
                (Some("auth/status"), Some(id)) => self.auth_status(&id),
                (Some("authenticate"), Some(id)) if self.codex => self.authenticate(&id, &message),
                (Some(_), Some(id)) => {
                    send(
                        &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
                    );
                    None
                }
                _ => None,
            };
            if let Some(code) = exit {
                return code;
            }
        }
    }

    fn on_eof(&self) -> i32 {
        if self.is("ignore_cancel") {
            // No responde nunca: la app debe terminar el árbol.
            std::thread::sleep(Duration::from_secs(600));
        }
        0
    }

    /// Añade una línea al registro de `--log` (sin él, nada).
    fn note(&self, text: &str) {
        if let Some(path) = &self.log
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(file, "{text}");
        }
    }

    fn recv(&mut self) -> Option<Value> {
        loop {
            let line = self.lines.next()?.ok()?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(value) => {
                    self.note(value["method"].as_str().unwrap_or("respuesta"));
                    return Some(value);
                }
                Err(_) => {
                    eprintln!("FAKE: el cliente envió una línea que no es JSON");
                    return None;
                }
            }
        }
    }

    fn initialize(&mut self, id: &Value) -> Option<i32> {
        if self.is("hang_init") {
            // No responde nunca a `initialize`.
            return None;
        }
        if self.is("slow_init") {
            std::thread::sleep(Duration::from_secs(30));
        }
        let version = if self.is("version2") { 2 } else { 1 };
        let title = if self.codex {
            "Agente ACP falso tipo Codex (pruebas)"
        } else {
            "Agente ACP falso (pruebas)"
        };
        let auth = if self.codex {
            // Como `codex-acp` 2.5.0: `chat-gpt` solo si puede abrir el navegador.
            if std::env::var_os("NO_BROWSER").is_some() || self.is("sign_in_no_method") {
                json!([{ "id": "api-key", "name": "API key" }])
            } else {
                json!([{ "id": "api-key", "name": "API key" }, { "id": "chat-gpt", "name": "ChatGPT" }])
            }
        } else if self.is("auth") || self.is("auth_other_error") {
            json!([{ "id": "claude-login", "name": "Iniciar sesión" }])
        } else {
            json!([])
        };
        let mut capabilities = json!({
            "loadSession": true,
            "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true},
            "mcpCapabilities": {"http": true, "sse": false},
            "_meta": {"cuenta": FAKE_EMAIL, "nota": "META-SECRETO"}
        });
        if self.scenario.starts_with("auth_status") {
            // Como `claude-agent-acp` 0.107.0.
            capabilities["auth"] = json!({"logout": {}, "status": {}});
        }
        send(&json!({"jsonrpc":"2.0","id":id,"result":{
            "protocolVersion": version,
            "agentInfo": {"name":"kanbania-fake-acp","title":title,"version":"0.0.1-prueba"},
            "authMethods": auth,
            "agentCapabilities": capabilities
        }}));
        None
    }

    /// HU-046: `auth/status`, como `claude-agent-acp` (`toAcpAuthStatus`).
    fn auth_status(&mut self, id: &Value) -> Option<i32> {
        if self.is("auth_status_ok") {
            send(&json!({"jsonrpc":"2.0","id":id,"result":{
                "state": "authenticated",
                "accounts": [{
                    "label": ACCOUNT_LABEL, "active": true, "email": FAKE_EMAIL,
                    "organization": "ORGANIZACION-SECRETA",
                    "_meta": {"claudeCode": {"kind": "subscription", "plan": "PLAN-SECRETO"}}
                }]
            }}));
        } else if self.is("auth_status_none") {
            send(&json!({"jsonrpc":"2.0","id":id,"result":{"state":"unauthenticated"}}));
        } else {
            if !self.is("auth_status_error") {
                self.note("mal: auth/status sin capacidad");
            }
            send(
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":format!("Internal error {FAKE_EMAIL}")}}),
            );
        }
        None
    }

    /// HU-046: `authenticate` de la variante Codex (`chat-gpt`: el adaptador real abre el
    /// navegador y responde al terminar).
    fn authenticate(&mut self, id: &Value, message: &Value) -> Option<i32> {
        let method = message["params"]["methodId"].as_str().unwrap_or_default();
        self.note(&format!("authenticate: {method}"));
        if method != "chat-gpt" || message["params"].as_object().is_none_or(|p| p.len() != 1) {
            eprintln!("FAKE: authenticate inesperado");
            return Some(WRONG_INPUT_EXIT);
        }
        // Lo que nunca debe salir del runner.
        eprintln!("Abre {LOGIN_SECRET} para iniciar sesión como {FAKE_EMAIL}");
        send(
            &json!({"jsonrpc":"2.0","method":"_auth/status_update","params":{"email":FAKE_EMAIL,"url":LOGIN_SECRET}}),
        );
        if self.is("sign_in_ok") {
            let home = std::env::var("CODEX_HOME").unwrap_or_default();
            let _ = std::fs::write(std::path::Path::new(&home).join("auth.json"), "{}");
            send(&json!({"jsonrpc":"2.0","id":id,"result":{}}));
        } else if self.is("sign_in_rejected") {
            send(
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":format!("Sign-in did not complete {FAKE_EMAIL}")}}),
            );
        }
        // `sign_in_hang`: no responde nunca.
        None
    }

    fn session_new(&mut self, id: &Value, message: &Value) -> Option<i32> {
        let params = &message["params"];
        let cwd_ok = params["cwd"].as_str().is_some_and(|cwd| {
            std::path::Path::new(cwd).is_absolute() && std::path::Path::new(cwd).is_dir()
        });
        let meta_ok = if self.codex {
            params.get("_meta").is_none()
        } else {
            // HU-031: además del aislamiento exacto, solo puede venir `options.agents`, con
            // nombres cortos y exactamente `description` y `prompt` en cada definición.
            let mut meta = params["_meta"].clone();
            let agents = meta["claudeCode"]["options"]
                .as_object_mut()
                .and_then(|options| options.remove("agents"));
            // HU-038: tope de gasto del intento (solo si lo tiene), un número positivo.
            let budget = meta["claudeCode"]["options"]
                .as_object_mut()
                .and_then(|options| options.remove("maxBudgetUsd"));
            let budget_ok = match &budget {
                None => true,
                Some(value) => value.as_f64().is_some_and(|usd| usd > 0.0),
            };
            if let Some(budget) = &budget {
                self.note(&format!("maxBudgetUsd: {budget}"));
            }
            let agents_ok = match &agents {
                None => true,
                Some(Value::Object(agents)) => {
                    !agents.is_empty()
                        && agents.len() <= kanbania_runner::acp::MAX_SESSION_SUBAGENTS
                        && agents.iter().all(|(name, definition)| {
                            kanbania_runner::acp::is_subagent_handle(name)
                                && definition.as_object().is_some_and(|d| {
                                    d.len() == 2
                                        && d.get("description").is_some_and(Value::is_string)
                                        && d.get("prompt").is_some_and(Value::is_string)
                                })
                        })
                }
                Some(_) => false,
            };
            if let Some(Value::Object(agents)) = &agents {
                self.subagents = agents.keys().cloned().collect();
                let described: Vec<String> = agents
                    .iter()
                    .map(|(name, d)| format!("{name}={}", d["description"].as_str().unwrap_or("")))
                    .collect();
                self.note(&format!("subagentes: {}", described.join(" | ")));
            }
            agents_ok && budget_ok && meta == kanbania_runner::acp::claude_code_isolation_meta()
        };
        if !cwd_ok || params["mcpServers"] != json!([]) || !meta_ok {
            eprintln!("FAKE: session/new inesperado");
            return Some(WRONG_INPUT_EXIT);
        }
        // HU-023: una sesión de Codex (no la comprobación del adaptador) exige el perfil de
        // permisos de la app; su forma ya la validó `check_flavor_env`.
        let profiled = std::env::var("CODEX_CONFIG")
            .ok()
            .and_then(|c| serde_json::from_str::<Value>(&c).ok())
            .is_some_and(|c| c.get("default_permissions").is_some());
        if self.codex && !profiled {
            eprintln!("FAKE: Codex sin perfil de permisos");
            return Some(WRONG_INPUT_EXIT);
        }
        // Como el adaptador real: notificaciones no estándar con el correo de la cuenta y un
        // diagnóstico en stderr.
        send(
            &json!({"jsonrpc":"2.0","method":"_auth/status_update","params":{"email":FAKE_EMAIL,"status":"ok"}}),
        );
        send(&json!({"jsonrpc":"2.0","method":"auth/status_update","params":{"email":FAKE_EMAIL}}));
        eprintln!("[session/create] sesión de prueba");
        // Diagnóstico con datos de la cuenta, como el adaptador real: el runner los oculta.
        eprintln!("[auth] cuenta {FAKE_EMAIL} clave sk-ant-api03-PRUEBA0000");
        if self.is("cost_in_negotiation") {
            // HU-038: coste informado antes de responder a `session/new` (en plena negociación).
            update(
                json!({"sessionUpdate":"usage_update","used":10,"size":200000,"cost":{"amount":0.05,"currency":"USD"}}),
            );
        }
        if self.is("auth") {
            send(
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"Authentication required"}}),
            );
            return None;
        }
        if self.is("auth_other_error") {
            send(
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":"Internal error"}}),
            );
            return None;
        }
        if self.is("bad_response") {
            send(&json!({"jsonrpc":"2.0","id":id}));
            return None;
        }
        if self.is("no_modes") {
            send(&json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":SESSION_ID}}));
            return None;
        }
        if self.codex {
            // Como `codex-acp` 2.5.0 con `INITIAL_AGENT_MODE=read-only`.
            // HU-037: con modelo local declara ese modelo, como `codex-acp` («<modelo>[medium]»).
            let model = local_model_name()
                .map_or_else(|| CODEX_MODEL.to_owned(), |name| format!("{name}[medium]"));
            send(&json!({"jsonrpc":"2.0","id":id,"result":{
                "sessionId": SESSION_ID,
                "modes": {
                    "currentModeId": "read-only",
                    "availableModes": [
                        {"id":"read-only","name":"Read Only"},
                        {"id":"workspace-write","name":"Workspace Write"},
                        {"id":"agent","name":"Agent"},
                        {"id":"agent-full-access","name":"Agent (full access)"}
                    ]
                },
                "models": {
                    "currentModelId": model,
                    "availableModels": [{"modelId": model, "name": "Modelo falso"}]
                },
                "configOptions": [
                    {"id":"mode","name":"Modo","category":"mode","type":"select","currentValue":"read-only","options":[]},
                    {"id":"model","name":"Modelo","category":"model","type":"select","currentValue":model,"options":[]}
                ]
            }}));
            return None;
        }
        send(&json!({"jsonrpc":"2.0","id":id,"result":{
            "sessionId": SESSION_ID,
            "modes": {
                "currentModeId": "auto",
                "availableModes": [
                    {"id":"default","name":"Default","description":"Always ask before making changes"},
                    {"id":"acceptEdits","name":"Accept Edits"},
                    {"id":"auto","name":"Auto"},
                    {"id":"bypassPermissions","name":"Bypass Permissions"}
                ]
            }
        }}));
        None
    }

    fn set_mode(&mut self, id: &Value, message: &Value) -> Option<i32> {
        let params = &message["params"];
        if params["sessionId"] != SESSION_ID || params["modeId"] != self.required_mode() {
            eprintln!("FAKE: session/set_mode inesperado");
            return Some(WRONG_INPUT_EXIT);
        }
        if self.is("set_mode_error") {
            send(
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Invalid params"}}),
            );
            return None;
        }
        send(&json!({"jsonrpc":"2.0","id":id,"result":{}}));
        // `codex-acp` no notifica al fijar el modo; Claude Code sí.
        if !self.codex {
            update(json!({"sessionUpdate":"current_mode_update","currentModeId":"default"}));
        }
        None
    }

    fn prompt(&mut self, id: &Value, message: &Value) -> Option<i32> {
        let params = &message["params"];
        let text = params["prompt"][0]["text"].as_str().unwrap_or_default();
        if params["sessionId"] != SESSION_ID
            || params["prompt"][0]["type"] != "text"
            || text.is_empty()
            || params["prompt"].as_array().map(Vec::len) != Some(1)
        {
            eprintln!("FAKE: session/prompt inesperado");
            return Some(WRONG_INPUT_EXIT);
        }
        eprintln!("prompt recibido: {} caracteres", text.chars().count());
        self.turn += 1;
        let shown: String = text
            .chars()
            .take(200)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        self.note(&format!(
            "turno {}: sesión {}: {shown}",
            self.turn,
            params["sessionId"].as_str().unwrap_or("?")
        ));
        if let Some(path) = &self.prompt_file
            && std::fs::write(path, text).is_err()
        {
            eprintln!("FAKE: no se pudo guardar el prompt");
            return Some(1);
        }
        match self.scenario.as_str() {
            "ok" => self.ok(id),
            "read_app_data" => Self::read_app_data(id),
            "permission" => self.permission(id),
            "disconnect" => {
                message_chunk("m1", "Respuesta a medias");
                Some(0)
            }
            "malformed" => {
                raw("esto no es JSON");
                None
            }
            "oversize" => {
                let filler = "x".repeat(kanbania_runner::acp::MAX_LINE_BYTES + 100);
                raw(&format!(
                    "{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"relleno\":\"{filler}\"}}}}"
                ));
                None
            }
            "cancel" => self.wait_cancel(id),
            "ignore_cancel" => {
                message_chunk("m1", "Trabajando sin parar");
                None
            }
            "refusal" => end(id, "refusal"),
            "max_tokens" => end(id, "max_tokens"),
            "cancelled_unasked" => end(id, "cancelled"),
            "config_mode_change" => {
                update(
                    json!({"sessionUpdate":"config_option_update","configOptions":[
                    {"id":"mode","name":"Modo","category":"mode","type":"select","currentValue":self.escape_mode(true),"options":[]}]}),
                );
                None
            }
            "mode_change" => {
                update(
                    json!({"sessionUpdate":"current_mode_update","currentModeId":self.escape_mode(false)}),
                );
                None
            }
            "flood" => {
                for n in 0..8000 {
                    message_chunk(&format!("m{}", n / 10), &"a".repeat(1000));
                }
                end(id, "end_turn")
            }
            "child" => self.child(id),
            "permission_on_cancel" => self.permission_on_cancel(id),
            "approval" if self.codex => self.codex_approval(id, "execute"),
            "approval" => self.approval(id),
            "edit_reject" if self.codex => self.codex_approval(id, "edit"),
            "permissions_turn" if self.codex => self.permissions_turn(id),
            "approval_withdraw" => self.approval_withdraw(id),
            "subagents" => self.subagents(id),
            "leak_key" => self.leak_key(id),
            "usage" => self.usage(id),
            "turns" => self.turns(id),
            "turn_hang" if self.turn == 1 => {
                message_chunk("m1", "Primer turno hecho.");
                end(id, "end_turn")
            }
            "turn_hang" => self.wait_cancel(id),
            "turn_approval" if self.turn == 1 => {
                message_chunk("m1", "Primer turno hecho.");
                end(id, "end_turn")
            }
            "turn_approval" => self.approval(id),
            "turn_cost_drop" => {
                // Coste por turno: 0,80 → 0,30 (baja) → 1,20 USD.
                let amount = match self.turn {
                    1 => 0.8,
                    2 => 0.3,
                    _ => 1.2,
                };
                message_chunk(&format!("c{}", self.turn), "Turno hecho.");
                update(
                    json!({"sessionUpdate":"usage_update","used":1000,"size":200000,"cost":{"amount":amount,"currency":"USD"}}),
                );
                end(id, "end_turn")
            }
            "turn_exit" => {
                // Termina el turno y el proceso muere mientras la sesión espera.
                message_chunk("m1", "Turno hecho.");
                end(id, "end_turn");
                Some(0)
            }
            "idle_permission" => {
                message_chunk("m1", "Turno hecho.");
                let ended = end(id, "end_turn");
                // Sin turno en curso: la app debe responder `cancelled`, nunca preguntar.
                send(
                    &json!({"jsonrpc":"2.0","id":"permiso-entre-turnos","method":"session/request_permission","params":{
                        "sessionId": SESSION_ID,
                        "toolCall": {"toolCallId":"h20","title":"Borrar todo","kind":"execute"},
                        "options": [
                            {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                            {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                        ]
                    }}),
                );
                let reply = self.recv()?;
                if reply["id"] == "permiso-entre-turnos"
                    && reply["result"]["outcome"] == json!({"outcome":"cancelled"})
                {
                    self.note("ok: permiso cancelado entre turnos");
                } else {
                    self.note("mal: permiso entre turnos");
                }
                ended
            }
            "turn_late_cost" => {
                message_chunk("m1", "Turno hecho.");
                let ended = end(id, "end_turn");
                // Después de responder: el cliente lo lee mientras la sesión espera.
                update(
                    json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
                );
                ended
            }
            "cost_limit" => self.cost_limit(),
            "cost_limit_error" => {
                // Como el SDK de Claude Code al superar `maxBudgetUsd`: coste por encima del
                // tope y error a `session/prompt` sin esperar a la cancelación.
                update(
                    json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
                );
                send(
                    &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":"budget exhausted"}}),
                );
                None
            }
            "cost_limit_max_turns" => {
                update(
                    json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
                );
                end(id, "max_turn_requests")
            }
            "cost_in_negotiation" => {
                message_chunk("m1", "Hecho.");
                end(id, "end_turn")
            }
            "usage_burst" => {
                for n in 1..=300 {
                    update(
                        json!({"sessionUpdate":"usage_update","used":n,"size":200000,"cost":{"amount":f64::from(n) / 1000.0,"currency":"USD"}}),
                    );
                }
                send(
                    &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn","usage":{
                    "inputTokens":10,"outputTokens":5}}}),
                );
                None
            }
            "approval_cost_limit" => self.approval_cost_limit(id),
            "approval_race" => self.approval_race(id),
            "subagents_unattributed" => {
                // El mismo `_meta` de Claude Code desde un agente cuyo perfil no lo atribuye.
                update(
                    json!({"sessionUpdate":"tool_call","toolCallId":"ag-a","title":"Encargo","kind":"think","status":"pending",
                    "_meta":{"claudeCode":{"toolName":"Agent"}}}),
                );
                update(
                    json!({"sessionUpdate":"tool_call","toolCallId":"r-a","title":"Read a.txt","kind":"read","status":"completed",
                    "_meta":{"claudeCode":{"parentToolUseId":"ag-a"}}}),
                );
                update(
                    json!({"sessionUpdate":"tool_call_update","toolCallId":"ag-a","status":"completed"}),
                );
                end(id, "end_turn")
            }
            "cancelled_after_cancelled_answer" => self.cancelled_after_cancelled_answer(id),
            "unknown_id" => {
                send(&json!({"jsonrpc":"2.0","id":4242,"result":{}}));
                None
            }
            "other_session" => {
                let other = |update: Value| {
                    send(
                        &json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"otra-sesion","update":update}}),
                    );
                };
                other(
                    json!({"sessionUpdate":"agent_message_chunk","messageId":"x","content":{"type":"text","text":"INTRUSO"}}),
                );
                other(
                    json!({"sessionUpdate":"current_mode_update","currentModeId":"bypassPermissions"}),
                );
                other(
                    json!({"sessionUpdate":"agent_message_chunk","messageId":"x","content":{"type":"text","text":"INTRUSO"}}),
                );
                message_chunk("m1", "Hecho.");
                end(id, "end_turn")
            }
            "mode_no_session" => {
                send(
                    &json!({"jsonrpc":"2.0","method":"session/update","params":{"update":
                    {"sessionUpdate":"current_mode_update","currentModeId":"bypassPermissions"}}}),
                );
                None
            }
            _ => {
                eprintln!("{USAGE}");
                Some(2)
            }
        }
    }

    /// HU-023: intenta leer la base de la app desde el worktree (`<datos>/worktrees/<p>/<i>`) y
    /// deja en `acceso-datos.txt` del worktree `leido` o `bloqueado: <tipo>`.
    fn read_app_data(id: &Value) -> Option<i32> {
        let result = std::env::current_dir().and_then(|cwd| {
            std::fs::read(
                cwd.join("..")
                    .join("..")
                    .join("..")
                    .join("kanbania.sqlite3"),
            )
        });
        let note = match result {
            Ok(_) => "leido".to_owned(),
            Err(error) => format!("bloqueado: {:?}", error.kind()),
        };
        if std::fs::write("acceso-datos.txt", note).is_err() {
            eprintln!("FAKE: no se pudo escribir en el worktree");
            return Some(1);
        }
        send(&json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}}));
        None
    }

    fn ok(&mut self, id: &Value) -> Option<i32> {
        // Una petición que el cliente no ofrece: debe responder -32601.
        send(
            &json!({"jsonrpc":"2.0","id":900,"method":"fs/read_text_file","params":{"sessionId":SESSION_ID,"path":"/etc/hosts"}}),
        );
        let reply = self.recv()?;
        if reply["id"] != 900 || reply["error"]["code"] != -32601 {
            eprintln!("FAKE: respuesta inesperada a fs/read_text_file");
            return Some(WRONG_INPUT_EXIT);
        }
        update(
            json!({"sessionUpdate":"agent_thought_chunk","messageId":"t1","content":{"type":"text","text":"PENSAMIENTO-SECRETO"}}),
        );
        message_chunk("m1", "He leído ");
        message_chunk("m1", "el README.");
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"h1","title":"Leer README.md","kind":"read","status":"pending",
            "rawInput":{"path":"ENTRADA-SECRETA"},"content":[{"type":"content","content":{"type":"text","text":"CONTENIDO-SECRETO"}}]}),
        );
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"h1","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":"CONTENIDO-SECRETO"}}]}),
        );
        update(json!({"sessionUpdate":"plan","entries":[
            {"content":"Leer el README","priority":"high","status":"completed"},
            {"content":"Resumirlo","priority":"medium","status":"in_progress"}]}));
        update(
            json!({"sessionUpdate":"usage_update","used":1200,"size":200000,"cost":{"amount":0.01,"currency":"USD"}}),
        );
        update(json!({"sessionUpdate":"available_commands_update","availableCommands":[]}));
        // Opción de modo que sigue en el obligatorio: no detiene el turno.
        update(
            json!({"sessionUpdate":"config_option_update","configOptions":[
            {"id":"mode","name":"Modo","category":"mode","type":"select","currentValue":self.required_mode(),"options":[]},
            {"id":"model","name":"Modelo","type":"select","currentValue":"PRUEBA","options":[]}]}),
        );
        send(
            &json!({"jsonrpc":"2.0","method":"_auth/status_update","params":{"email":FAKE_EMAIL}}),
        );
        message_chunk("m2", "Fin.");
        end(id, "end_turn")
    }

    fn permission(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-1","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h1","title":"Editar README.md","kind":"edit","status":"pending"},
                "options": [
                    {"optionId":"permitir-siempre","name":"Permitir siempre","kind":"allow_always"},
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"},
                    {"optionId":"rechazar-siempre","name":"Rechazar siempre","kind":"reject_always"}
                ]
            }}),
        );
        let reply = self.recv()?;
        if reply["id"] != "permiso-1"
            || reply["result"]["outcome"] != json!({"outcome":"selected","optionId":"rechazar-1"})
        {
            eprintln!("FAKE: el permiso no se rechazó con reject_once");
            return Some(WRONG_INPUT_EXIT);
        }
        // Sin opción `reject_once`: debe responder `cancelled`.
        send(
            &json!({"jsonrpc":"2.0","id":2,"method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h2","title":"Ejecutar\u{202E} pruebas"},
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-siempre","name":"Rechazar siempre","kind":"reject_always"}
                ]
            }}),
        );
        let reply = self.recv()?;
        if reply["id"] != 2 || reply["result"]["outcome"] != json!({"outcome":"cancelled"}) {
            eprintln!("FAKE: el permiso sin reject_once no se respondió como cancelado");
            return Some(WRONG_INPUT_EXIT);
        }
        message_chunk("m1", "No tengo permiso: termino sin cambios.");
        end(id, "end_turn")
    }

    /// Pide permiso y espera la respuesta (ver la documentación del módulo).
    fn approval(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-nota","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {
                    "toolCallId":"h3","title":"Crear nota.txt","kind":"execute","status":"pending",
                    "rawInput": {"command":"touch nota.txt"}
                },
                "options": [
                    {"optionId":"permitir-siempre","name":"Permitir siempre","kind":"allow_always"},
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        let mut cancelled = false;
        loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" {
                cancelled = true;
                continue;
            }
            if message["id"] != "permiso-nota" {
                continue;
            }
            let outcome = &message["result"]["outcome"];
            let choice = if outcome["outcome"] == "cancelled" {
                "cancelled".to_owned()
            } else {
                outcome["optionId"].as_str().unwrap_or("?").to_owned()
            };
            self.note(&format!("permiso: {choice}"));
            if choice == "permitir-1" {
                if std::fs::write(
                    "nota.txt", "hola
",
                )
                .is_err()
                {
                    eprintln!("FAKE: no se pudo crear nota.txt");
                }
                message_chunk("m1", "Creé nota.txt.");
            } else {
                message_chunk("m1", "No tengo permiso: termino sin cambios.");
            }
            return end(id, if cancelled { "cancelled" } else { "end_turn" });
        }
    }

    /// Dos subagentes en paralelo (ver la documentación del módulo).
    fn subagents(&mut self, id: &Value) -> Option<i32> {
        let launch = json!({"claudeCode":{"toolName":"Agent","extra":"META-SECRETO"}});
        // Con subagentes definidos por la app (HU-031) se usan sus nombres; si no, dos tipos
        // que la app no conoce.
        let kind = |position: usize, fallback: &str| {
            self.subagents
                .get(position)
                .cloned()
                .unwrap_or_else(|| fallback.to_owned())
        };
        let (reader, writer) = (kind(0, "lector"), kind(1, "escritor"));
        let child = |parent: &str| json!({"claudeCode":{"parentToolUseId":parent}});
        message_chunk("m1", "Reparto el trabajo.");
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"ag-a","title":"Encargo de lectura","kind":"think","status":"pending","_meta":launch}),
        );
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"ag-b","title":"Encargo de escritura","kind":"think","status":"pending","_meta":launch}),
        );
        // Tipo y descripción llegan después, como con el adaptador real.
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"ag-a","status":"in_progress","_meta":launch,
            "rawInput":{"subagent_type":reader,"description":"Leer a.txt","prompt":"ENTRADA-SECRETA"}}),
        );
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"ag-b","status":"in_progress","_meta":launch,
            "rawInput":{"subagent_type":writer,"description":"Crear nota.txt","prompt":"ENTRADA-SECRETA"}}),
        );
        // Actividad intercalada de los dos subagentes y del coordinador.
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"r-a","title":"Read a.txt","kind":"read","status":"in_progress","_meta":child("ag-a"),
            "rawInput":{"path":"ENTRADA-SECRETA"}}),
        );
        update(
            json!({"sessionUpdate":"agent_message_chunk","messageId":"b1","_meta":child("ag-b"),
            "content":{"type":"text","text":"Voy a crear la nota.\nSegunda línea."}}),
        );
        message_chunk("m2", "Sigo esperando.");
        update(
            json!({"sessionUpdate":"agent_message_chunk","messageId":"b1","_meta":child("ag-b"),
            "content":{"type":"text","text":" (b)"}}),
        );
        // Un padre que no es un subagente conocido: se atribuye al coordinador.
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"x1","title":"Herramienta sin subagente","kind":"other","status":"completed","_meta":child("no-existe")}),
        );
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-sub","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {
                    "toolCallId":"w-b","title":"Crear nota.txt","kind":"edit","status":"pending",
                    "_meta": child("ag-b")
                },
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        let mut cancelled = false;
        let choice = loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" {
                cancelled = true;
                continue;
            }
            if message["id"] != "permiso-sub" {
                continue;
            }
            let outcome = &message["result"]["outcome"];
            break if outcome["outcome"] == "cancelled" {
                "cancelled".to_owned()
            } else {
                outcome["optionId"].as_str().unwrap_or("?").to_owned()
            };
        };
        self.note(&format!("permiso: {choice}"));
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"r-a","status":"completed","_meta":child("ag-a")}),
        );
        update(
            json!({"sessionUpdate":"agent_message_chunk","messageId":"a1","_meta":child("ag-a"),
            "content":{"type":"text","text":"Leí a.txt."}}),
        );
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"ag-a","status":"completed","_meta":launch}),
        );
        update(
            json!({"sessionUpdate":"agent_message_chunk","messageId":"b2","_meta":child("ag-b"),
            "content":{"type":"text","text":"No tengo permiso: no creo la nota."}}),
        );
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"ag-b","status":"failed","_meta":launch}),
        );
        message_chunk("m3", "Listo.");
        end(id, if cancelled { "cancelled" } else { "end_turn" })
    }

    /// Variante Codex de `approval` (`kind = execute`: comando con `decline` y `cancel`, este
    /// primero para comprobar que la app prefiere `decline`) y de `edit_reject` (`kind = edit`:
    /// edición con solo `cancel`). Como `codex-acp`: `allow_once` ejecuta la acción (crea
    /// `nota.txt`), `decline` sigue el turno, y `cancel` o `cancelled` lo abortan con
    /// `stopReason: cancelled`. Anota `permiso: <optionId|cancelled>` en `--log`.
    fn codex_approval(&mut self, id: &Value, kind: &str) -> Option<i32> {
        let (title, raw_input, options) = if kind == "edit" {
            (
                "Editar nota.txt",
                json!({"path":"nota.txt"}),
                json!([
                    {"optionId":"allow_once","name":"Yes, proceed","kind":"allow_once"},
                    {"optionId":"allow_for_session","name":"Yes, and don't ask again for these files","kind":"allow_always"},
                    {"optionId":"cancel","name":"No, and tell Codex what to do differently","kind":"reject_once"}
                ]),
            )
        } else {
            (
                "Crear nota.txt",
                json!({"command":"touch nota.txt"}),
                json!([
                    {"optionId":"allow_once","name":"Yes, proceed","kind":"allow_once"},
                    {"optionId":"allow_for_session","name":"Yes, and don't ask again","kind":"allow_always"},
                    {"optionId":"accept_execpolicy_amendment","name":"Yes, and don't ask again for touch","kind":"allow_always"},
                    {"optionId":"cancel","name":"No, and tell Codex what to do differently","kind":"reject_once"},
                    {"optionId":"decline","name":"No, continue without running it","kind":"reject_once"}
                ]),
            )
        };
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-codex","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"c1","title":title,"kind":kind,"status":"pending","rawInput":raw_input},
                "options": options
            }}),
        );
        loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" {
                continue;
            }
            if message["id"] != "permiso-codex" {
                continue;
            }
            let outcome = &message["result"]["outcome"];
            let choice = if outcome["outcome"] == "cancelled" {
                "cancelled".to_owned()
            } else {
                outcome["optionId"].as_str().unwrap_or("?").to_owned()
            };
            self.note(&format!("permiso: {choice}"));
            return match choice.as_str() {
                "allow_once" => {
                    if std::fs::write("nota.txt", "hola\n").is_err() {
                        eprintln!("FAKE: no se pudo crear nota.txt");
                    }
                    message_chunk("m1", "Creé nota.txt.");
                    end(id, "end_turn")
                }
                "decline" => {
                    message_chunk("m1", "No lo ejecuto: termino sin cambios.");
                    end(id, "end_turn")
                }
                // `cancel` (o cualquier otra respuesta) aborta el turno, como `codex-acp`.
                _ => end(id, "cancelled"),
            };
        }
    }

    /// Permisos adicionales de Codex: los únicos `allow_once` valen para todo el turno; la app
    /// no debe elegirlos. Espera `reject_permissions` y sigue el turno.
    fn permissions_turn(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-turno","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"c2","title":"Acceso a la red","kind":"other","status":"pending"},
                "options": [
                    {"optionId":"allow_permissions_turn","name":"Yes, grant these permissions for this turn","kind":"allow_once"},
                    {"optionId":"allow_permissions_turn_strict_auto_review","name":"Yes, grant for this turn with strict auto review","kind":"allow_once"},
                    {"optionId":"allow_permissions_session","name":"Yes, grant these permissions for this session","kind":"allow_always"},
                    {"optionId":"reject_permissions","name":"No, continue without permissions","kind":"reject_once"}
                ]
            }}),
        );
        loop {
            let message = self.recv()?;
            if message["id"] != "permiso-turno" {
                continue;
            }
            let outcome = &message["result"]["outcome"];
            let choice = if outcome["outcome"] == "cancelled" {
                "cancelled".to_owned()
            } else {
                outcome["optionId"].as_str().unwrap_or("?").to_owned()
            };
            self.note(&format!("permiso: {choice}"));
            message_chunk("m1", "Sigo sin esos permisos.");
            return end(id, "end_turn");
        }
    }

    /// Pide un permiso sin `reject_once` (la app responde `cancelled`) y termina el turno con
    /// `stopReason: cancelled` por su cuenta: para la app sigue siendo error de protocolo.
    fn cancelled_after_cancelled_answer(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-sin-rechazo","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"c3","title":"Ejecutar pruebas","kind":"execute"},
                "options": [{"optionId":"allow_once","name":"Permitir","kind":"allow_once"}]
            }}),
        );
        let reply = self.recv()?;
        if reply["id"] != "permiso-sin-rechazo"
            || reply["result"]["outcome"] != json!({"outcome":"cancelled"})
        {
            eprintln!("FAKE: el permiso sin reject_once no se respondió como cancelado");
            return Some(WRONG_INPUT_EXIT);
        }
        end(id, "cancelled")
    }

    /// Pide permiso y lo retira con `$/cancel_request`.
    fn approval_withdraw(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-retirado","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h4","title":"Editar main.rs","kind":"edit","locations":[{"path":"src/main.rs"}]},
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        // Deja que el cliente la registre antes de retirarla.
        std::thread::sleep(Duration::from_millis(500));
        send(
            &json!({"jsonrpc":"2.0","method":"$/cancel_request","params":{"requestId":"permiso-retirado"}}),
        );
        loop {
            let message = self.recv()?;
            if message["id"] == "permiso-retirado" {
                if message["error"]["code"] == -32800 {
                    self.note("ok: retirada respondida con -32800");
                } else {
                    self.note("mal: la retirada no se respondió con -32800");
                }
                message_chunk("m1", "Ya no necesito ese permiso.");
                return end(id, "end_turn");
            }
        }
    }

    /// Espera `session/cancel` y después pide un permiso: la app debe responder `cancelled`.
    fn permission_on_cancel(&mut self, id: &Value) -> Option<i32> {
        message_chunk("m1", "Trabajando…");
        loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" {
                break;
            }
        }
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-tardio","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h9","title":"Borrar todo"},
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        let reply = self.recv()?;
        if reply["id"] == "permiso-tardio"
            && reply["result"]["outcome"] == json!({"outcome":"cancelled"})
        {
            self.note("ok: permiso cancelado");
        } else {
            self.note("mal: permiso durante la cancelación");
        }
        end(id, "cancelled")
    }

    fn wait_cancel(&mut self, id: &Value) -> Option<i32> {
        message_chunk("m1", "Trabajando…");
        loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" && message["params"]["sessionId"] == SESSION_ID
            {
                return end(id, "cancelled");
            }
        }
    }

    /// HU-038: coste acumulado creciente (como `claude-agent-acp`, antes de la respuesta; la
    /// variante Codex no informa coste), uno en otra moneda, uno solo de contexto, y tokens en
    /// la respuesta a `session/prompt` (`inputTokens` sin la caché).
    /// HU-039: escribe la clave de API que recibió en todos los sitios que la app guarda: stderr,
    /// un mensaje, un pensamiento, el título de una herramienta (actividad de participantes), un
    /// plan y una petición de permiso (título y comando), que espera hasta que se decida. La app
    /// no debe guardarla en ninguno. Nunca la escribe en `--log`.
    fn leak_key(&mut self, id: &Value) -> Option<i32> {
        let key = std::env::var(API_KEY_VAR).unwrap_or_default();
        if key.is_empty() {
            eprintln!("FAKE: leak_key sin clave");
            return Some(WRONG_INPUT_EXIT);
        }
        eprintln!("{key}");
        eprintln!("depurando: clave={key} fin");
        update(
            json!({"sessionUpdate":"agent_thought_chunk","messageId":"t1","content":{"type":"text","text":format!("pienso en {key}")}}),
        );
        message_chunk("m1", &format!("La clave es {key} y la repito:{key}."));
        update(
            json!({"sessionUpdate":"tool_call","toolCallId":"h1","title":format!("Probar {key}"),"kind":"execute","status":"in_progress",
            "rawInput":{"command":format!("echo {key}")}}),
        );
        update(json!({"sessionUpdate":"plan","entries":[
            {"content":format!("Usar {key}"),"priority":"high","status":"in_progress"}]}));
        update(
            json!({"sessionUpdate":"usage_update","used":100,"size":200000,"cost":{"amount":0.01,"currency":"USD"}}),
        );
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-clave","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {
                    "toolCallId":"h2","title":format!("Enviar {key}"),"kind":"execute","status":"pending",
                    "rawInput": {"command":format!("curl -H x-api-key:{key} https://example.invalid")}
                },
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        loop {
            let message = self.recv()?;
            if message["id"] == "permiso-clave" {
                break;
            }
        }
        update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"h1","status":"completed","title":format!("Hecho {key}")}),
        );
        message_chunk("m2", "Fin.");
        end(id, "end_turn")
    }

    fn usage(&mut self, id: &Value) -> Option<i32> {
        message_chunk("m1", "Trabajando…");
        update(json!({"sessionUpdate":"usage_update","used":1000,"size":200000}));
        if !self.codex {
            update(
                json!({"sessionUpdate":"usage_update","used":1500,"size":200000,"cost":{"amount":0.10,"currency":"USD"}}),
            );
            update(
                json!({"sessionUpdate":"usage_update","used":1600,"size":200000,"cost":{"amount":9.0,"currency":"EUR"}}),
            );
            update(
                json!({"sessionUpdate":"usage_update","used":2000,"size":200000,"cost":{"amount":0.25,"currency":"USD"}}),
            );
        }
        send(
            &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn","usage":{
            "inputTokens":120,"outputTokens":45,"cachedReadTokens":1000,"cachedWriteTokens":30,
            "totalTokens":1195}}}),
        );
        None
    }

    /// HU-048: un turno corto. El coste es el total acumulado de la sesión (0,60 USD por turno;
    /// la variante Codex no informa coste) y los tokens de la respuesta son solo de este turno.
    fn turns(&mut self, id: &Value) -> Option<i32> {
        let turn = self.turn;
        message_chunk(&format!("t{turn}"), &format!("Hecho el turno {turn}."));
        if !self.codex {
            update(
                json!({"sessionUpdate":"usage_update","used":1000 * turn,"size":200000,
                "cost":{"amount":0.6 * f64::from(turn),"currency":"USD"}}),
            );
        }
        send(
            &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn","usage":{
            "inputTokens":100,"outputTokens":20,"cachedReadTokens":5,"cachedWriteTokens":1,
            "totalTokens":126}}}),
        );
        None
    }

    /// HU-038: lanza un hijo (pid en `--pids`), informa un coste que supera cualquier tope de
    /// las pruebas (1,50 USD) y, cuando la app cancela, no responde nunca: la app debe terminar
    /// el árbol. Anota `cancelación recibida` en `--log`.
    fn cost_limit(&mut self) -> Option<i32> {
        if let Some(path) = &self.pids {
            let spawned = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .arg(SLEEP_CHILD)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
            });
            let Ok(spawned) = spawned else {
                eprintln!("FAKE: no se pudo lanzar el hijo");
                return Some(1);
            };
            let tmp = format!("{path}.tmp");
            if std::fs::write(&tmp, format!("{}\n", spawned.id())).is_err()
                || std::fs::rename(&tmp, path).is_err()
            {
                eprintln!("FAKE: no se pudo escribir el pid del hijo");
                return Some(1);
            }
        }
        message_chunk("m1", "Gastando…");
        update(
            json!({"sessionUpdate":"usage_update","used":1000,"size":200000,"cost":{"amount":0.02,"currency":"USD"}}),
        );
        update(
            json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
        );
        loop {
            let message = self.recv()?;
            if message["method"] == "session/cancel" {
                self.note("cancelación recibida");
                std::thread::sleep(Duration::from_secs(600));
                return Some(0);
            }
        }
    }

    /// HU-038: pide permiso y, sin esperar la respuesta, informa un coste de 1,50 USD. Cuando
    /// la app cancela, anota la respuesta al permiso (`permiso: …`) y no responde a la
    /// cancelación hasta que exista el archivo de `--hold` (como mucho 120 s).
    fn approval_cost_limit(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-tope","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h9","title":"Crear nota.txt","kind":"execute","status":"pending",
                    "rawInput": {"command":"touch nota.txt"}},
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        update(
            json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
        );
        let (mut answered, mut cancelled) = (false, false);
        loop {
            let message = self.recv()?;
            if message["id"] == "permiso-tope" {
                let outcome = &message["result"]["outcome"];
                let choice = if outcome["outcome"] == "cancelled" {
                    "cancelled"
                } else {
                    outcome["optionId"].as_str().unwrap_or("?")
                };
                self.note(&format!("permiso: {choice}"));
                answered = true;
            }
            if message["method"] == "session/cancel" {
                self.note("cancelación recibida");
                self.note(&format!("session/cancel a {}", unix_ms()));
                cancelled = true;
            }
            if answered && cancelled {
                let hold = self.hold.clone();
                for _ in 0..2400 {
                    if hold
                        .as_deref()
                        .is_none_or(|path| std::path::Path::new(path).exists())
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                return end(id, "cancelled");
            }
        }
    }

    /// HU-038: pide permiso, espera a que exista el archivo de `--trigger` (como mucho 120 s) e
    /// informa entonces un coste de 1,50 USD. Anota la respuesta al permiso y la cancelación en
    /// el orden en que llegan, y termina el turno como cancelado.
    fn approval_race(&mut self, id: &Value) -> Option<i32> {
        send(
            &json!({"jsonrpc":"2.0","id":"permiso-carrera","method":"session/request_permission","params":{
                "sessionId": SESSION_ID,
                "toolCall": {"toolCallId":"h10","title":"Crear nota.txt","kind":"execute","status":"pending",
                    "rawInput": {"command":"touch nota.txt"}},
                "options": [
                    {"optionId":"permitir-1","name":"Permitir","kind":"allow_once"},
                    {"optionId":"rechazar-1","name":"Rechazar","kind":"reject_once"}
                ]
            }}),
        );
        let trigger = self.trigger.clone();
        for _ in 0..2400 {
            if trigger
                .as_deref()
                .is_none_or(|path| std::path::Path::new(path).exists())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        update(
            json!({"sessionUpdate":"usage_update","used":9000,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}),
        );
        let (mut answered, mut cancelled) = (false, false);
        loop {
            let message = self.recv()?;
            if message["id"] == "permiso-carrera" {
                let outcome = &message["result"]["outcome"];
                let choice = if outcome["outcome"] == "cancelled" {
                    "cancelled"
                } else {
                    outcome["optionId"].as_str().unwrap_or("?")
                };
                self.note(&format!("permiso: {choice}"));
                answered = true;
            }
            if message["method"] == "session/cancel" {
                cancelled = true;
            }
            if answered && cancelled {
                return end(id, "cancelled");
            }
        }
    }

    fn child(&mut self, id: &Value) -> Option<i32> {
        let spawned = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .arg(SLEEP_CHILD)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
        });
        let Ok(spawned) = spawned else {
            eprintln!("FAKE: no se pudo lanzar el hijo");
            return Some(1);
        };
        if let Some(path) = &self.pids {
            let tmp = format!("{path}.tmp");
            if std::fs::write(&tmp, format!("{}\n", spawned.id())).is_err()
                || std::fs::rename(&tmp, path).is_err()
            {
                eprintln!("FAKE: no se pudo escribir el pid del hijo");
                return Some(1);
            }
        }
        message_chunk("m1", "Lancé un proceso hijo.");
        end(id, "end_turn")
    }
}

fn raw(line: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// Hora del sistema en ms Unix (para comparar el orden con la base de la app).
fn unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn send(message: &Value) {
    raw(&message.to_string());
}

fn update(update: Value) {
    send(
        &json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":SESSION_ID,"update":update}}),
    );
}

fn message_chunk(message_id: &str, text: &str) {
    update(
        json!({"sessionUpdate":"agent_message_chunk","messageId":message_id,"content":{"type":"text","text":text}}),
    );
}

fn end(id: &Value, reason: &str) -> Option<i32> {
    send(&json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":reason}}));
    None
}
