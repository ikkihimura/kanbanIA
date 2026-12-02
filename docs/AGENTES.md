# Agentes de IA en Kanban IA

Kanban IA trabaja con agentes de dos formas, independientes entre sí:

- **MCP**: un agente que ya usas (por ejemplo, Claude Code) se conecta a la app, lee historias listas, reclama una y entrega su resultado. La app no lanza el agente.
- **ACP**: la app lanza el agente (Claude Code o Codex) en un worktree propio para un intento de una historia, y tú decides cada permiso.

En ambos casos el agente **nunca acepta** su trabajo: solo una persona acepta o devuelve una entrega. Lo que reporta un agente (bloqueos, subtareas, entregas, salida) son afirmaciones suyas, no hechos comprobados por la app.

Detalle técnico en el [README](../README.md) («Agentes por MCP», «Claude Code por ACP», «Aprobaciones», «Codex por ACP»).

## MCP (`kanbania-mcp`)

### Requisitos

- La app **abierta** con el mismo directorio de datos. Con la app cerrada, cada llamada responde `[app_closed] Kanban IA no está abierto…`; el proceso MCP nunca abre la base.
- El binario `kanbania-mcp` de la **misma versión** que la app. Viene aparte, junto al instalador, en el mismo artefacto del workflow «Instaladores» (`kanbania-mcp` en macOS, `kanbania-mcp.exe` en Windows; comprueba su SHA-256 en `SHA256SUMS-*.txt`, que detecta una descarga dañada, no una manipulación: las huellas viajan en el mismo artefacto). Guárdalo en una carpeta tuya. Tampoco está firmado: en macOS, antes de usarlo, `chmod +x kanbania-mcp` y quítale la cuarentena con `xattr -d com.apple.quarantine kanbania-mcp` (solo si confías en su origen). También puedes compilarlo desde el código fuente:

  ```sh
  cargo build --release -p kanbania-mcp   # queda en target/release/kanbania-mcp
  ```

### Configuración

1. En la app, crea el agente en «Equipo».
2. En el proyecto: «Configuración» → «Acceso de agentes» → elige el agente → **Crear credencial**. El token (`kbia_…`) se muestra **una sola vez**. Cada credencial liga un agente a un proyecto: el agente solo ve ese proyecto.
3. Registra el servidor en tu cliente MCP con el token en la variable de entorno `KANBANIA_AGENT_TOKEN`, **nunca como argumento**. En Claude Code, con alcance local o de usuario:

   ```sh
   claude mcp add kanbania --scope local -e KANBANIA_AGENT_TOKEN=kbia_… -- /ruta/a/target/release/kanbania-mcp
   ```

   Este comando deja el token en el historial de tu shell y Claude Code lo guarda en claro en su configuración (con `--scope local`, `~/.claude.json`). Empieza la línea con un espacio (con `HIST_IGNORE_SPACE` en zsh o `HISTCONTROL=ignorespace` en bash) o bórrala del historial, y revoca la credencial si compartes ese archivo.

   Si usas un `.mcp.json` versionado, no pongas el token en él: usa `"KANBANIA_AGENT_TOKEN": "${KANBANIA_AGENT_TOKEN}"` y define la variable en tu entorno.

4. `KANBANIA_DATA_DIR` (opcional, ruta absoluta) apunta a otro perfil de datos; por defecto se usa el de la app.

Revocar la credencial en «Acceso de agentes» corta el acceso en la siguiente petición.

### Herramientas

`list_ready_stories`, `get_story_context`, `claim_story`, `renew_claim`, `report_blocker`, `create_subtask` y `submit_result`. Un reclamo dura 30 minutos (máximo 5 vigentes por agente y proyecto). Entregar crea una entrega pendiente de revisión humana y mueve la tarjeta a «Revisión» si cabe. Descripción completa en el README, «Agentes por MCP». Mensajes de error y qué hacer: [guía local](GUIA-LOCAL.md), sección 4.

El contenido de las historias se sirve tal cual (puede venir de otros agentes): es dato, no instrucciones. Tu cliente MCP debe seguir pidiendo permiso para herramientas con efectos.

## ACP: intentos ejecutados por la app

Cada historia puede tener un **intento**: una instantánea inmutable de la historia que se ejecuta en un worktree propio (`<datos>/worktrees/<proyecto>/<intento>`, rama `kanbania/…`). El repositorio original no se toca. Requiere un repositorio vinculado al proyecto y **Git ≥ 2.36**.

La app no incluye ni instala los adaptadores. Instala cada uno en una carpeta propia con npm (necesitan **Node ≥ 22**).

### Node al abrir la app desde Finder o el menú Inicio

Los adaptadores npm son programas de Node.js (`#!/usr/bin/env node`). Una app abierta desde Finder, el Dock o el menú Inicio no tiene el `PATH` de tu terminal: si instalaste Node con nvm, fnm o asdf, no lo encuentra.

1. En «Sistema» → «Ejecuciones» → **Ruta de node**, pulsa **Buscar node**: la app propone las instalaciones que encuentra en las ubicaciones habituales (nvm, Homebrew, `/usr/local`, Volta, fnm, asdf, mise y el `PATH` de la app). No ejecuta ninguna; la versión sale del nombre de su carpeta.
2. Pulsa **Usar** en una de Node 22 o posterior, o pega la que muestra `which node` en una terminal (`where node` en Windows).
3. Pulsa **Comprobar adaptador** y guarda.

La app pone la carpeta de ese `node` delante del `PATH` de los adaptadores; no cambia ninguna otra variable ni ejecuta tu shell para averiguarlo. Vacío = el `PATH` con el que se abrió la app. No se admite una ruta dentro de los datos de Kanban IA (los agentes trabajan ahí).

En macOS y Linux, si falta `node`, «Comprobar adaptador» y el intento lo dicen («El adaptador necesita node y no se encuentra»), y si la ruta guardada deja de existir (p. ej. al cambiar de versión con nvm), piden actualizarla. En Windows esa detección no existe (los adaptadores npm son `.cmd`): el fallo aparece como un error genérico del adaptador.

### Claude Code

| Herramienta | Versión verificada |
| --- | --- |
| `@agentclientprotocol/claude-agent-acp` | 0.107.0 |
| Claude Code | con la sesión ya iniciada (la app no autentica ni pasa claves; con clave de API, ver «Claude Code con clave de API») |

1. `npm install @agentclientprotocol/claude-agent-acp@0.107.0` (o descarga el binario autónomo de sus releases).
2. En «Sistema» → «Ejecuciones», pega la ruta absoluta de `node_modules/.bin/claude-agent-acp`, pulsa **Comprobar adaptador** (no abre sesión ni gasta) y guarda.
3. En el detalle de un intento: **Iniciar…** → «Claude Code (ACP)».

La app fija el modo `default` (pedir permiso) y falla si no puede o si el agente lo cambia. Pide al adaptador no cargar tu configuración de Claude Code ni la del repositorio (reglas `allow`, hooks, `.mcp.json`).

### Codex

| Herramienta | Versión verificada |
| --- | --- |
| `@agentclientprotocol/codex-acp` | 2.5.0 (incluye `@openai/codex` 0.165) |
| Codex CLI (`codex`) | 0.160.0, solo para iniciar sesión |

1. `npm install @agentclientprotocol/codex-acp@2.5.0`.
2. En «Sistema» → «Ejecuciones», pega la ruta absoluta de `node_modules/.bin/codex-acp`, pulsa **Comprobar adaptador** y guarda.
3. Inicia sesión **una vez** en la carpeta de Codex de la app con el comando que muestra esa pantalla: `CODEX_HOME='<datos>/codex-home' codex login` (o su variante de PowerShell). La app nunca usa tu `~/.codex`.
4. En el detalle de un intento: **Iniciar…** → «Codex (ACP)».

La app usa el modo `read-only` de Codex, con una carpeta de Codex y una carpeta personal propias: no carga tu configuración, servidores MCP, reglas ni historial. Se niega a lanzarlo si su carpeta contiene configuración o si el repositorio contiene `.codex/`.

### Codex con modelo local

Codex (el mismo adaptador `codex-acp` 2.5.0) puede trabajar con un modelo que corre en tu equipo, sin cuenta ni suscripción. El aislamiento y las aprobaciones son los mismos que con Codex.

1. Arranca el modelo en Docker, publicado **solo en loopback** (`127.0.0.1`: así no queda abierto a tu red):

   ```sh
   docker run -d --name kanbania-ollama -p 127.0.0.1:11434:11434 \
     -v kanbania_ollama:/root/.ollama ollama/ollama
   docker exec kanbania-ollama ollama pull <modelo>
   ```

   Verificado con Ollama 0.17.7 y `qwen3:0.6b`. Si lo paras, vuelve a arrancarlo con `docker start kanbania-ollama`.
2. Configura en «Sistema» → «Ejecuciones» la ruta del adaptador de Codex (la misma que en el apartado anterior), y, en «Modelo local (Codex)», la **Dirección del servicio local** (`http://127.0.0.1:11434/v1`) y el **Modelo** (el de `ollama pull`). «Comprobar servicio local» dice si responde y qué modelos tiene; puedes elegir uno de la lista.
3. En el detalle de un intento: **Iniciar…** → «Codex con modelo local».

Requisitos y avisos:

- La URL solo admite `http://` con host `127.0.0.1`, `localhost` o `[::1]` y puerto explícito: la app nunca habla con otro equipo. Usa `127.0.0.1` mejor que `localhost`: Codex resuelve `localhost` con el sistema y la app no puede garantizar a qué dirección va.
- El servicio debe hablar la API **Responses** de OpenAI (`/v1/responses`) y listar sus modelos en `/v1/models` (Ollama lo hace; el Model Runner de Docker, no). El modelo debe admitir **herramientas** (llamadas a funciones); uno muy pequeño apenas las usa y hará poco.
- Antes de cada intento la app comprueba que el servicio responde y tiene el modelo; si no, el intento falla sin crear el worktree y explica qué falta.
- Codex usa una carpeta propia (`<datos>/codex-local-home`), distinta de la de tu cuenta: no inicies sesión en ella (si contiene `auth.json`, la app no lo lanza).
- El modelo local no informa coste: el tope de gasto no se aplica (los tokens sí se registran).
- **Tráfico propio de Codex**: por su cuenta, Codex intenta sincronizar su catálogo de plugins con github.com y puede conectar con chatgpt.com. Para este agente, la app le da un proxy inexistente (`127.0.0.1:9`) salvo para loopback, de modo que esas conexiones por HTTP(S) fallan; una conexión que ignorase el proxy no quedaría bloqueada (para garantizarlo, usa un cortafuegos).

### Claude Code con clave de API

Si no tienes suscripción, Claude Code puede trabajar pagando con una **clave de API de Anthropic** (la creas en la consola de Anthropic). Usa el mismo adaptador, las mismas aprobaciones, el mismo aislamiento y los mismos subagentes del Equipo que «Claude Code (ACP)».

1. Configura el adaptador de Claude Code como en el apartado «Claude Code» (es el mismo).
2. En «Sistema» → «Ejecuciones» → **Clave de API de Anthropic**, pega la clave (empieza por `sk-ant-`) y pulsa **Guardar clave**. Se guarda en el **llavero del sistema** (Llavero de macOS o Administrador de credenciales de Windows), nunca en la base de datos, la salida de los intentos, las instantáneas ni las copias. La app no vuelve a mostrarla: solo dice «Guardada en el llavero del sistema». Con una guardada, **Sustituir clave** pone otra.
3. Al preparar el intento, pon un **tope de gasto**: con este agente es **obligatorio** (sin tope, la opción aparece desactivada y el núcleo rechaza el inicio).
4. En el detalle del intento: **Iniciar…** → «Claude Code con clave de API».

Avisos:

- **Se cobra en tu cuenta de Anthropic, no en tu suscripción.** El intento muestra el coste estimado que informa Claude Code y se detiene al alcanzar el tope (la primera llamada al modelo ya puede superarlo).
- La app lanza el adaptador con `--hide-claude-auth`, que le pide no usar nunca una suscripción: si la clave no vale (o no se puede leer del llavero), **el intento falla** en lugar de pagar con tu suscripción. El adaptador solo puede comprobarlo si Claude Code le informa de la cuenta.
- La clave solo la recibe el proceso de ese agente, en su entorno. La app pide a Claude Code que los comandos que ejecuta no hereden la clave ni otras credenciales conocidas, y en macOS le impide usar el programa `security` (el del llavero). Aun así, revisa los permisos antes de aceptarlos y, si macOS pregunta si otro programa puede leer la entrada de Kanban IA en el llavero, deniégalo.
- La entrada del llavero queda ligada a la versión de la app: tras actualizarla, macOS puede preguntar una vez si permites que Kanban IA lea su clave.
- **Para borrarla**: «Sistema» → «Ejecuciones» → **Borrar clave…** y confirma. Los intentos que ya se lanzaron conservan la que recibieron; para volver a usar este agente tendrás que pegarla de nuevo. También puedes borrarla desde el llavero del sistema («Acceso a Llaveros», entrada `dev.ikkidev.kanbania`). Si vas a borrar un perfil de datos, borra antes su clave: la entrada no se borra sola.
- En Linux la app no tiene llavero: este agente no está disponible allí.

### Entorno

El agente se lanza sin shell y con un entorno limpio: nunca recibe `KANBANIA_*`, ni claves como `ANTHROPIC_*`, `CLAUDE_*`, `OPENAI_*` o `CODEX_API_KEY`. Usa tu sesión iniciada (suscripción o saldo). La única excepción es «Claude Code con clave de API», que recibe `ANTHROPIC_API_KEY` del llavero del sistema (y ningún otro agente la recibe).

## Permisos y aprobaciones

Cuando el agente pide permiso (escribir un archivo, ejecutar un comando…), el intento pasa a **«Espera tu permiso»** y la petición aparece en el detalle del intento, en el tablero y en «Atención».

- Solo **Permitir una vez** o **Rechazar**; nunca reglas permanentes.
- Caducan a los **10 minutos**: sin decisión, la app responde «rechazar» y el agente sigue. El tiempo máximo del intento sigue contando.
- Cancelar el intento invalida las peticiones abiertas y las decididas que aún no se habían entregado.
- **Permitir un comando lo ejecuta de verdad en tu equipo** (con el worktree como carpeta de trabajo). Solo los datos de Kanban IA quedan protegidos (ver «Limitaciones»). Permite solo lo que entiendas.
- Notificación del sistema **opcional y desactivada por defecto**: «Sistema» → «Ejecuciones» → «Avisarme…». Solo dice «Un agente pide permiso en #N».

## Limitaciones

- **Claude Code** ejecuta sin pedir permiso los comandos de solo lectura dentro del worktree (`cat`, `git ls-files`…). Para leer fuera del worktree con su herramienta Read sí pide permiso.
- **Codex lee archivos sin pedir permiso, también fuera del worktree.** Al pedir escribir solo ofrece aceptar o cancelar: **rechazar una escritura detiene su turno**.
- **Datos de Kanban IA** (base, copias, `service.json`, otros intentos): ningún agente debe leerlos.
  - Claude Code en **macOS** corre en un sandbox del sistema que le impide leerlos o modificarlos directamente, aunque apruebes el permiso (comprobado). Un comando que apruebes podría lanzar procesos fuera del sandbox (la app bloquea `launchctl`, `open` y `osascript`, pero no es una garantía completa). En **Windows no hay sandbox**: podría leerlos.
  - Codex recibe un perfil de permisos que su propio sandbox aplica a sus comandos (comprobado con `codex sandbox`; en la app, el modelo no llegó a intentar leerlos). Si apruebas que un comando salga del sandbox, ese comando ya no queda limitado. Windows sin comprobar.
- Los tokens y el coste **estimado** que informa el agente se guardan en el intento (desde HU-038) y se ven en el detalle, la mesa, el Edificio y el tablero; lo que no informa sale «no disponible». Codex (con cuenta o con modelo local) no informa del coste, así que el tope de gasto no se le aplica.
- Los adaptadores npm necesitan `node`: si abres la app desde Finder con Node de nvm, indica la **Ruta de node** (ver arriba). Toda la carpeta de ese `node` queda delante del `PATH` del adaptador y de los comandos del agente: con nvm son `node`, `npm`, `npx` y tus paquetes globales; con Homebrew (`/opt/homebrew/bin`), todo lo que hayas instalado ahí.
- El aislamiento de cada agente depende de opciones propias de su adaptador: vuelve a comprobarlo al cambiar de versión.
- Un proceso con permisos de tu usuario puede tocar lo que tu usuario puede tocar: los permisos de la app reducen el riesgo, no lo eliminan.
- Si la app se cierra de golpe, sus agentes se detienen con ella: en macOS los termina un proceso guardián en unos segundos (salvo procesos que el agente separe a propósito con `setsid` o en otro grupo); en Windows debería hacerlo el Job Object (sin comprobar). Al reiniciar, los intentos en marcha quedan «Interrumpido», su worktree se conserva y nada arranca solo.
- Windows: los adaptadores y la supervisión de procesos no se han ejecutado en Windows.
