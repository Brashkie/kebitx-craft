# Montar un servidor de Kebitx Craft

Esta guía es para quien quiere abrir un servidor a sus amigos o a Internet. Explica cómo arrancarlo, cómo moderarlo, de qué se protege solo y de qué no.

---

## Arrancar

```sh
kebitx-craft --server --world mi_mundo --port 25599 --max-players 20 --max-view 12
```

| Opción | Qué hace | Por defecto |
|---|---|---|
| `--world NOMBRE` | El mundo, en `saves/NOMBRE` | `server` |
| `--port N` | Puerto TCP | `25599` |
| `--max-players N` | Jugadores a la vez | `32` |
| `--max-view N` | Chunks (3–32) que el servidor mantiene cargados alrededor de cada jugador | `16` |
| `--no-save` | No guarda nada (para pruebas) | |

El servidor no abre ninguna ventana y funciona sin pantalla: sirve un VPS con Linux.

Para que entren desde Internet, abre el puerto TCP en el router o en el cortafuegos del servidor. Los jugadores se conectan con `--connect TU_IP:25599 --name SuNombre`, o desde el menú.

**Versiones:** el cliente y el servidor deben hablar el mismo protocolo. Si un jugador ve `protocol N not supported`, uno de los dos tiene que actualizarse.

## Moderar desde la consola

| Comando | Qué hace |
|---|---|
| `list` | Quién está y dónde |
| `say <texto>` | Un mensaje del servidor a todos |
| `kick <nombre> [motivo]` | Echa a un jugador |
| `ban <nombre>` | Echa al jugador y bloquea su dirección IP, también para las próximas veces |
| `unban <dirección>` | Quita un bloqueo |
| `bans` | Las direcciones bloqueadas |
| `weather rain` / `weather clear` | Cambia el clima |
| `save` | Guarda ahora (además se guarda solo cada minuto) |
| `stop` | Guarda y apaga |

Los bloqueos se guardan en `saves/MUNDO/bans.txt`, una dirección por línea. Puedes editar ese archivo con el servidor apagado; `#` empieza un comentario.

## De qué se protege solo

| Ataque | Qué hace el servidor |
|---|---|
| Abrir cientos de conexiones | Como mucho 4 por dirección IP, y un tope total de jugadores más 8 conexiones esperando el saludo. Las demás se rechazan con un motivo. |
| Conectar y no decir nada | Quien no saluda en 10 segundos queda fuera. |
| Mandar datos sin parar | Lee como mucho 256 KB por conexión en cada tick; el resto espera y TCP frena al cliente. Un mensaje mal formado o de más de 1 MB desconecta. |
| No leer lo que se le envía | Si su cola pasa de 16 MB, se le desconecta en vez de llenar la memoria. |
| Romper o poner bloques en masa | 20 ediciones por segundo (ráfagas de 40). Lo que pasa del límite se rechaza y se corrige en el cliente. |
| Golpear criaturas en masa | 10 golpes por segundo (ráfagas de 20). |
| Spam en el chat | 5 líneas seguidas y luego 1 por segundo; cada línea se limpia de caracteres de control y se corta a 120. |
| Editar lejos o atravesar paredes | Cada edición se valida: distancia a los ojos del jugador, bloque permitido, objetivo real. |
| Teletransportarse | El servidor nunca mueve a un jugador más rápido que volando con sprint: le sigue a esa velocidad. Así no puede editar lejos ni obligar al servidor a generar mundo en otra parte. |
| Posiciones `NaN` o infinitas | Desconectan. Sin esto, una distancia `NaN` habría pasado la comprobación de alcance. |
| Pedir una distancia de visión enorme | El servidor carga como mucho `--max-view` chunks por jugador. |
| Nombres raros o repetidos | 1–16 letras, dígitos, `_` o `-`, y un nombre no puede estar dos veces. |

Cada caso de la tabla tiene su prueba en [`crates/kbx_net/tests/security.rs`](../crates/kbx_net/tests/security.rs). Esas pruebas atacan un servidor real con sockets TCP.

## De qué no se protege (todavía)

- **No hay cuentas.** El servidor no sabe quién es quién: cualquiera puede entrar con un nombre que esté libre. Si alguien se hace pasar por otro, banea su dirección.
- **No hay cifrado.** El tráfico, chat incluido, viaja en claro, así que nadie debería escribir contraseñas en el chat.
- **Sin protección contra trampas de movimiento finas:** volar, atravesar un bloque o ir un poco más rápido de la cuenta pasan, siempre que no superen la velocidad de vuelo.
- **Los bloqueos son por IP.** Una IP dinámica, una VPN o una red compartida (la misma IP para muchos) los hacen menos útiles.
- **Ataques de red de verdad** (inundaciones SYN, DDoS): eso se para antes de llegar al juego, en el cortafuegos o en el proveedor.

## Mods y add-ons en el servidor

Los add-ons (`addons/*.yaml`, `*.toml`, `*.json`) se compilan al arrancar y se envían a los jugadores: bloques, recetas y criaturas. Son datos, y no pueden tocar nada fuera del juego.

Los **mods nativos** (`mods/`) son código máquina. Corren aislados en su propio proceso, pero en Windows aún pueden leer archivos y usar la red. **En un servidor público, instala solo los mods de gente en la que confíes.**

## Consejos

- Pon el servidor en un usuario sin privilegios y en su propia carpeta.
- Haz copias de `saves/MUNDO` de vez en cuando (por ejemplo, con `save` y luego copiando la carpeta).
- Con muchos jugadores repartidos por el mapa, cada uno mantiene cargada su zona. Si el servidor va justo, baja `--max-view` o `--max-players`.
