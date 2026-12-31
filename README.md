# Neon Invaders

[![CI](https://github.com/ansromanov/neon-invanders/actions/workflows/ci.yml/badge.svg)](https://github.com/ansromanov/neon-invanders/actions/workflows/ci.yml)

A neon Space Invaders written in Rust. It runs natively on Windows, Linux and macOS, and in the browser.

![Neon Invaders gameplay](assets/game.png)

Version 1 was a pygame project for the **AWS Build Classic Games with Amazon Q Developer CLI** challenge. Version 2 is a full rewrite; the old code is in the git history.

## Features

- Five tetromino power-ups: extra life, freeze, triple shot, shield, rapid fire
- Elite enemies, divers that leave the formation, and a boss every fifth wave
- Enemies march faster as their ranks thin out; quick kills multiply the score up to x8
- HDR rendering with bloom, shockwaves and enemies that shatter into their own pixels
- Music and sounds synthesized in real time; the music builds up during a wave
- No asset files: sprites, font, background and audio are all code
- Keyboard, mouse and touch

## Run

You need [Rust](https://rustup.rs). On Linux also install the ALSA headers (`libasound2-dev`).

```bash
git clone https://github.com/ansromanov/neon-invanders.git
cd neon-invanders
cargo run --release
```

In the browser (WebGPU, or WebGL2 where it is missing), on <http://localhost:8000>:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli
make serve
```

`make web` only builds the static site into `dist/`.

## Controls

| Action | Keyboard | Mouse or touch |
| --- | --- | --- |
| Move | ← → or A D | hold and drag |
| Fire | Space (hold) | hold |
| Pause | Esc or P | pause button (touch) |
| Full screen | F | |

"Effects: off" in the settings removes particles, camera shake, flashes and distortion.

Settings and the high score are kept in `~/.neon-invaders`, or in local storage in the browser.

## Code

| File | Contents |
| --- | --- |
| `src/game.rs` | Rules; no graphics, sound or clock, so it is easy to test |
| `src/scene.rs` | Turns the game state into shapes; particles and other effects |
| `src/art.rs` | Sprites and the font as text |
| `src/gfx.rs`, `src/shader.wgsl` | wgpu renderer |
| `src/audio.rs` | Synthesizer |
| `src/save.rs` | Settings and the high score |
| `src/main.rs` | Window, input, menus, frame loop |

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks.

## License

Educational project based on the classic Space Invaders game.
