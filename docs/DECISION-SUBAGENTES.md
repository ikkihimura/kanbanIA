# Subagentes observables por ACP (HU-029)

Investigación del 2026-11-30 con `@agentclientprotocol/claude-agent-acp` 0.107.0 (SDK de Claude 0.3.323) y `@agentclientprotocol/codex-acp` 2.5.0 (Codex 0.165.0). Decide el diseño de HU-030 (actividad por participante) y HU-031 (subagentes desde el Equipo).

Cada afirmación dice cómo se sabe: **real** (sesión con el modelo, solo suscripción, pruebas `#[ignore]` de `crates/runner/tests/acp_real.rs`), **código** (leído en el paquete instalado) o **sin comprobar**.

## Conclusión

- **Claude Code: sí.** Con el cliente actual (`clientCapabilities: {}`), todo lo que hace un subagente llega en la sesión del coordinador marcado con `_meta.claudeCode.parentToolUseId` = el `toolCallId` de la llamada `Agent` que lo lanzó. La app puede pasar las definiciones de subagentes por `_meta.claudeCode.options.agents` sin cargar ajustes del repositorio ni del usuario.
- **Codex: casi nada.** Tiene subagentes (`multi_agent`, activo por defecto), pero a nuestro cliente solo le llega que se lanzó o terminó uno; su actividad no se reenvía. En la mesa, Codex se verá como un coordinador solo.

## Claude Code

| Qué | Resultado | Cómo se sabe |
| --- | --- | --- |
| Lanzar un subagente | `tool_call` del coordinador con `_meta.claudeCode.toolName = "Agent"`; `rawInput.subagent_type` y `rawInput.description` llegan en `tool_call_update` posteriores | real |
| Herramientas del subagente | `tool_call`/`tool_call_update` con `parentToolUseId` | real (2 subagentes, `Read` cada uno) |
| Mensajes del subagente | `agent_message_chunk` con `parentToolUseId`, **solo** con `options.forwardSubagentText: true`; sin esa opción llegaron 0 caracteres | real |
| Paralelismo | Dos subagentes abiertos a la vez, intercalados en el tiempo y distinguibles por `parentToolUseId` | real |
| Definiciones desde la app | `options.agents` (`description`, `prompt`, `tools`, `model`) con `settingSources: []`: el modelo usó los dos subagentes definidos | real |
| Permisos de un subagente | `session/request_permission` normal, con `toolCall._meta.claudeCode.parentToolUseId`; rechazado → el archivo no se creó y el modo no cambió | real (`Write`, 1 de 1 atribuido) |
| Permiso sin atribuir | Si el permiso llega antes de registrarse la tarea, sale sin `parentToolUseId` | código |
| Pensamiento del subagente | No llegó contenido (0 caracteres) | real |
| Fin del subagente | El `tool_call_update` de la llamada `Agent` pasa a `completed` | real |
| Sandbox de HU-023 para subagentes | Corren dentro del mismo proceso del CLI, así que deberían heredarlo | sin comprobar |
| Modo `default` para subagentes | Pidió permiso para escribir, como el coordinador | real (un caso) |

Observado además en real:

- Los subagentes se lanzaron en segundo plano (`isAsync: true`) y el coordinador esperó sus resultados en el mismo turno.
- El resultado de la llamada `Agent` incluye rutas locales (`outputFile`) e identificadores internos: no deben mostrarse (ya se descarta el contenido de las herramientas).
- Con `settingSources: []` la sesión sigue anunciando órdenes de la cuenta (`available_commands_update` con entradas como `deep-research`), y un subagente comentó que el resultado de una lectura traía instrucciones ajenas a la petición. El aislamiento actual no cubre lo que viene de la cuenta: revisarlo en HU-031.

Riesgos del mecanismo (código):

- El adaptador **no filtra** `options`: lo esparce entero hacia el SDK. Por ahí entrarían `mcpServers`, `hooks`, `env`, `extraArgs`, `allowedTools`, `additionalDirectories`, `systemPrompt`… El `_meta` debe construirlo solo código de la app, con una estructura tipada.
- `AgentDefinition` admite campos que no deben usarse nunca: `permissionMode`, `mcpServers`, `background`, `memory`, `skills`, `initialPrompt`, `hooks`.
- Depende de la versión: volver a pasar las pruebas reales al subir el adaptador, igual que el aislamiento.
- No adoptar la capacidad `clientCapabilities.subagents` (sesiones hijas): es un borrador, cambia el ciclo del turno y oculta la llamada `Agent`.

## Codex

| Qué | Resultado | Cómo se sabe |
| --- | --- | --- |
| Subagentes | Existen: `codex features list` da `multi_agent stable true` | orden sin modelo |
| La app los desactiva | No: `CODEX_CONFIG` no toca `multi_agent` | código (`profile.rs`) |
| Lo que ve nuestro cliente | Un `tool_call` por lanzar, hablar o cerrar un subagente; los mensajes y comandos de los hijos no se reenvían | código |
| Permisos de un hijo | Se piden contra la sesión raíz, sin campo de atribución encontrado | código |
| Los hijos heredan `read-only` y el perfil de permisos de HU-023 | — | **sin comprobar** |
| El modelo llega a lanzar subagentes con nuestra configuración | — | **sin comprobar** (prueba `real_codex_reports_subagent_activity` preparada; sin ejecutar por decisión del propietario) |

Riesgo independiente de la mesa: hoy un intento de Codex podría lanzar subagentes cuya actividad la app no ve y cuyo aislamiento no está comprobado. Decisión del propietario (2026-11-30): desactivar `multi_agent` en `CODEX_CONFIG` hasta comprobarlo; se hace en HU-030 (CA-5). Comprobado sin modelo, con una carpeta de Codex vacía: `codex -c features.multi_agent=false features list` da `multi_agent stable false` (por defecto, `true`).

## Diseño para HU-030 y HU-031

1. **Participante = `parentToolUseId`.** Se mantiene `clientCapabilities: {}`. La llamada `Agent` abre un participante (id = su `toolCallId`, tipo = `rawInput.subagent_type`, que es dato del agente: se sanea y se valida contra los nombres que definió la app); su `completed`/`failed` lo cierra. Sin `parentToolUseId` = coordinador.
2. **Normalizador.** Texto pendiente por participante (hoy hay uno solo y dos subagentes en paralelo se mezclarían); cada línea `agent` del JSONL gana un campo opcional de participante (ausente = coordinador, compatible con las salidas existentes); tope de participantes por intento; un `parentToolUseId` desconocido va al coordinador con una nota `sys`.
3. **Definiciones.** Las genera el núcleo desde el Equipo, tipadas (`description`, `prompt`, `tools`, `model`), pasan por `contains_secret_like`, quedan en la instantánea (versión nueva) y su hash en el evento de sesión. El runner las añade al `_meta` de aislamiento. Nombre del subagente: patrón corto en ASCII.
4. **Globo de pensamiento.** La línea de actividad sale del título de la herramienta en curso y del mensaje en curso; para tener mensajes de subagentes hace falta `forwardSubagentText: true`. El contenido del pensamiento no llega: el globo muestra actividad, no razonamiento.
5. **Aprobaciones.** Guardar el participante del permiso, tolerando que falte.
6. **Codex.** Solo el coordinador, con `multi_agent` desactivado (HU-030, CA-5).

Implementado en HU-030 (2026-11-30): puntos 1, 2, 4 y 6, más la atribución del permiso en la salida y en el estado «esperando permiso» (la aprobación del núcleo aún no guarda el participante). Las definiciones desde el Equipo (punto 3) se implementaron en HU-031 (2026-11-30): solo `description` y `prompt` por definición, nombre generado por el núcleo, en la instantánea versión 2 y con los nombres enviados en el evento de sesión (no un hash aparte: el SHA-256 de la instantánea ya las cubre).

Sobre lo observado en HU-029 («la sesión anuncia órdenes de la cuenta»): una sonda sin modelo muestra que son las órdenes incorporadas de Claude Code (`deep-research`, `dataviz`…); las skills del usuario no aparecen. En la prueba real de HU-031 el modelo listó como tipos de subagente los incorporados más los dos de la app (no el plantado en `.claude/agents/` del repositorio) y reportó 0 herramientas `mcp__`. Se añadió `strictMcpConfig: true` como defensa. Comprobado en real con el cliente de la app: dos subagentes incorporados («Explore») en paralelo, herramientas y mensajes atribuidos a cada uno.

Plan alternativo (si al subir de versión dejara de funcionar): mostrar al coordinador y sus llamadas `Agent` como «delegó en <tipo>» con estado, sin conversación por subagente. Nunca simular actividad que no llegó.

## Cómo repetirlo

Adaptadores instalados aparte (`npm install --ignore-scripts @agentclientprotocol/claude-agent-acp@0.107.0`), solo suscripción, nunca en CI:

```sh
KANBANIA_ACP_REAL=<ruta>/claude-agent-acp/dist/index.js \
  cargo test -p kanbania-runner --features supervisor --test acp_real real_claude_code_reports_subagent_activity -- --ignored --nocapture
KANBANIA_ACP_REAL=<ruta>/claude-agent-acp/dist/index.js \
  cargo test -p kanbania-runner --features supervisor --test acp_real real_claude_code_subagent_permission_is_attributed -- --ignored --nocapture
```

`KANBANIA_ACP_REAL_SUBAGENT_MODEL` (por defecto `haiku`; `inherit` = el del coordinador). Resultados del 2026-11-30: ambas pasan (13 s y 8 s; un turno cada una).
