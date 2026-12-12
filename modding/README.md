# 🧩 Mods para Kebitx Craft

> 📄 **¿No programas, o quieres algo rápido y seguro?** Empieza por los [add-ons en YAML o TOML](addons/README.md): un archivo de texto que el juego compila a código máquina, y que puede traer bloques nuevos. Esta página es para los mods nativos, el nivel con control total.

Un mod es una **biblioteca nativa** (`.dll` en Windows, `.so` en Linux) que exporta una sola función C. Sirve cualquier lenguaje que sepa hacer eso: aquí hay un ejemplo en cada uno de los cuatro del motor.

| Ejemplo | Lenguaje | Qué hace |
|---|---|---|
| [`builder.c`](examples/builder.c) | 🔧 C | `/sphere RADIO [BLOQUE]` construye una esfera hueca donde miras |
| [`town_crier.zig`](examples/town_crier.zig) | ⚡ Zig | Anuncia el amanecer y la puesta de sol |
| [`shepherd.rs`](examples/shepherd.rs) | 🦀 Rust | `/herd N` llama a N musguitos |
| [`lucky_miner.S`](examples/lucky_miner.S) | ⚙️ ASM | Cada 10 bloques rotos, encuentras una lámpara |

> 🛡️ **Cada mod corre en su propio proceso**, que renuncia a sus permisos antes de cargarlo:
>
> | | Windows | Linux |
> |---|:-:|:-:|
> | Tocar la memoria del juego | ❌ | ❌ |
> | Escribir, crear o borrar archivos tuyos | ❌ | ❌ |
> | Abrir otros programas | ❌ | ❌ |
> | Usar la red | ⚠️ sí | ❌ |
> | Leer archivos | ⚠️ sí | ⚠️ sí |
>
> Sigue siendo código nativo: instala solo mods de gente en la que confíes, o mejor, compílalos tú.

## Instalar

Crea una carpeta `mods` en el directorio **desde el que arrancas el juego** y copia dentro la biblioteca. Se cargan por orden alfabético; `/mods` en el chat los lista y `--no-mods` los desactiva.

Los mods funcionan en **mundos locales** y en el **servidor dedicado** (copiados junto a él, para todos). No se cargan en un cliente conectado a un servidor ni en los benchmarks.

## Compilar los ejemplos

Desde la raíz del proyecto, con la carpeta `mods` ya creada.

**Windows**
```powershell
zig cc -shared -O2 -o mods/builder.dll modding/examples/builder.c
zig cc -shared -o mods/lucky_miner.dll modding/examples/lucky_miner.S
zig build-lib -dynamic -lc -O ReleaseSafe -I modding "-femit-bin=mods/town_crier.dll" modding/examples/town_crier.zig
rustc --edition 2024 -O --crate-type cdylib -o mods/shepherd.dll modding/examples/shepherd.rs
```

**Linux**
```sh
zig cc -shared -fPIC -O2 -o mods/builder.so modding/examples/builder.c
zig cc -shared -fPIC -o mods/lucky_miner.so modding/examples/lucky_miner.S
zig build-lib -dynamic -lc -O ReleaseSafe -I modding -femit-bin=mods/town_crier.so modding/examples/town_crier.zig
rustc --edition 2024 -O --crate-type cdylib -o mods/shepherd.so modding/examples/shepherd.rs
```

Un test del proyecto compila los cuatro con estas mismas opciones, los carga y comprueba lo que hacen.

## Escribir el tuyo

La referencia completa es [`kebitx_mod.h`](kebitx_mod.h). El mod más pequeño posible:

```c
#include "kebitx_mod.h"

static void hello(const KbxApi *api) { api->log(api->ctx, "hola desde un mod"); }

KBX_EXPORT const KbxMod *kbx_mod(void) {
    static const KbxMod mod = {.api_version = KBX_API_VERSION, .name = "hola", .init = hello};
    return &mod;
}
```

**El juego te avisa de** (todo es opcional):

| Función | Cuándo |
|---|---|
| `init` / `shutdown` | Al cargar el mundo / al salir |
| `tick` | Cada frame en que el mundo avanza (no en pausa) |
| `command` | Una línea del chat que empieza por `/` y el juego no conoce |
| `block_broken` / `block_placed` | El jugador rompe / coloca un bloque |

**Y tú puedes:** leer y cambiar bloques, saber dónde está y qué mira el jugador, darle objetos, cambiar la hora y el clima, consultar el bioma de un sitio, hacer aparecer criaturas, escribir en el chat y reproducir sonidos.

**Reglas**
- `KbxApi` solo es válido **durante la llamada** que lo recibe: no lo guardes.
- El juego espera a que termine cada llamada. Un `tick` lento baja los FPS, y si una llamada pasa de **4 segundos** el juego cierra el mod y sigue.
- Cada llamada cuesta ~15 µs por ir a otro proceso. Leer y poner bloques dentro de ella es barato: ponlos de una vez, no uno por `tick`.
- Lo que escribas con `printf` sale por la salida de errores del juego.
- El juego rechaza los bloques inexistentes, las alturas imposibles y la capa 0 (devuelve 0). Un puntero inválido cierra tu mod, no el juego.

**Compatibilidad:** `api_version` debe coincidir con la del juego; si no, el mod se rechaza con un aviso. Las funciones nuevas se añaden siempre al final de `KbxApi`, así que un mod de la versión 1 seguirá funcionando mientras esta no cambie. Lo añadido después se marca en la cabecera (`spawn_creature`, desde la 1.6; `biome`, `get_rain` y `set_rain`, desde la 1.13): si tu mod también debe correr en versiones anteriores, mira antes `api->size`.
