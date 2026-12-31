# Contributing to Neon Invaders

1. Create a branch and make the change.
2. Run `make check`: formatting, clippy and tests, the same as CI.
3. If you changed the picture, look at it. This renders four scenes to `target/*.ppm` without
   a window and prints frame times; it needs a graphics device, so CI skips it:

   ```bash
   cargo test --release -- --ignored --nocapture pictures
   ```

4. If you changed `src/shader.wgsl`, also open the browser version in Chrome (`make serve`).
   Its WGSL compiler is stricter than the one behind the native version and the tests.
5. Use [conventional commits](https://www.conventionalcommits.org), then open a pull request.

Keep `src/game.rs` free of rendering, sound and clocks: it takes elapsed time and input, and
reports what happened as events. New rules need a test there.
