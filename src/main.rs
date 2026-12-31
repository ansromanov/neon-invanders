//! Window, input, menus and the frame loop.

// No console window next to the game in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod audio;
mod game;
mod gfx;
mod save;
mod scene;

use audio::{Audio, Mix, Sound};
use game::{Difficulty, Event, Game, H, Input, Kind, W};
use gfx::Gfx;
use save::Save;
use scene::{Align, Canvas, Fx, Row};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use web_time::{Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen {
    Main,
    Settings,
    Playing,
    Paused,
    GameOver,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Start,
    Settings,
    Quit,
    Resume,
    ToMain,
    Sound,
    Music,
    Volume,
    Effects,
    Fps,
    Difficulty,
    Back,
}

#[derive(Default)]
struct Keys {
    left: bool,
    right: bool,
    fire: bool,
}

struct App {
    window: Option<Arc<Window>>,
    /// Empty until the graphics device is ready; in a browser that takes a few frames.
    gfx: Rc<RefCell<Option<Gfx>>>,
    audio: Option<Audio>,
    save: Save,
    screen: Screen,
    /// Where "back" leads from the settings.
    settings_from: Screen,
    selected: usize,
    /// The player's game, or a demo that plays by itself behind the main menu.
    game: Game,
    fx: Fx,
    canvas: Canvas,
    keys: Keys,
    pointer: (f32, f32),
    pointer_down: bool,
    touch: bool,
    last_frame: Instant,
    time: f32,
    screen_age: f32,
    frame_time: f32,
}

fn seed() -> u32 {
    SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u32)
}

impl App {
    fn new() -> Self {
        let save = Save::load();
        Self {
            window: None,
            gfx: Rc::default(),
            audio: None,
            screen: Screen::Main,
            settings_from: Screen::Main,
            selected: 0,
            game: Game::new(seed(), Difficulty::Normal),
            fx: Fx::new(save.effects),
            save,
            canvas: Canvas::default(),
            keys: Keys::default(),
            pointer: (W / 2.0, H / 2.0),
            pointer_down: false,
            touch: false,
            last_frame: Instant::now(),
            time: 0.0,
            screen_age: 0.0,
            frame_time: 1.0 / 60.0,
        }
    }

    fn is_demo(&self) -> bool {
        self.screen == Screen::Main
            || self.screen == Screen::Settings && self.settings_from == Screen::Main
    }

    fn show(&mut self, screen: Screen) {
        self.screen = screen;
        self.selected = 0;
        self.screen_age = 0.0;
        // A key held across screens must not steer the ship or skip the next menu.
        self.keys = Keys::default();
        self.pointer_down = false;
    }

    fn start(&mut self, screen: Screen) {
        self.game = Game::new(seed(), self.save.difficulty);
        self.fx = Fx::new(self.save.effects);
        self.show(screen);
    }

    fn keep_high_score(&mut self) {
        if !self.is_demo() && self.game.score > self.save.high_score {
            self.save.high_score = self.game.score;
            self.save.store();
        }
    }

    fn menu(&self) -> Vec<(Action, Row)> {
        let button = |action, label| (action, Row { label, value: String::new() });
        let option = |action, label, value: String| (action, Row { label, value });
        let switch = |on: bool| if on { "ON" } else { "OFF" }.to_string();
        match self.screen {
            Screen::Playing => vec![],
            Screen::Main => {
                let mut rows =
                    vec![button(Action::Start, "START"), button(Action::Settings, "SETTINGS")];
                if cfg!(not(target_arch = "wasm32")) {
                    rows.push(button(Action::Quit, "QUIT"));
                }
                rows
            }
            Screen::Paused => vec![
                button(Action::Resume, "RESUME"),
                button(Action::Settings, "SETTINGS"),
                button(Action::ToMain, "QUIT TO MENU"),
            ],
            Screen::GameOver => {
                vec![button(Action::Start, "PLAY AGAIN"), button(Action::ToMain, "MENU")]
            }
            Screen::Settings => {
                let mut rows = vec![
                    option(Action::Sound, "SOUND", switch(self.save.sound)),
                    option(Action::Music, "MUSIC", switch(self.save.music)),
                    option(Action::Volume, "VOLUME", format!("{}%", self.save.volume * 10)),
                    option(Action::Effects, "EFFECTS", switch(self.save.effects)),
                    option(Action::Fps, "SHOW FPS", switch(self.save.show_fps)),
                ];
                // The difficulty of a running game cannot change.
                if self.settings_from == Screen::Main {
                    let name = format!("{:?}", self.save.difficulty).to_uppercase();
                    rows.push(option(Action::Difficulty, "DIFFICULTY", name));
                }
                rows.push(button(Action::Back, "BACK"));
                rows
            }
        }
    }

    fn menu_top(&self) -> f32 {
        match self.screen {
            Screen::Main => 440.0,
            Screen::Settings => 250.0,
            _ => 410.0,
        }
    }

    fn activate(&mut self, action: Action, back: bool, event_loop: &ActiveEventLoop) {
        self.sound(Sound::Menu, 0.0);
        match action {
            Action::Start => self.start(Screen::Playing),
            Action::Settings => {
                self.settings_from = self.screen;
                self.show(Screen::Settings);
            }
            Action::Quit => event_loop.exit(),
            Action::Resume => self.show(Screen::Playing),
            Action::ToMain => {
                self.keep_high_score();
                self.start(Screen::Main);
            }
            Action::Back => self.show(self.settings_from),
            Action::Sound => self.save.sound ^= true,
            Action::Music => self.save.music ^= true,
            Action::Volume => {
                self.save.volume = (self.save.volume + if back { 10 } else { 1 }) % 11;
            }
            Action::Effects => {
                self.save.effects ^= true;
                self.fx = Fx::new(self.save.effects);
            }
            Action::Fps => self.save.show_fps ^= true,
            Action::Difficulty => {
                use Difficulty::*;
                self.save.difficulty = match (self.save.difficulty, back) {
                    (Easy, false) | (Hard, true) => Normal,
                    (Normal, false) | (Easy, true) => Hard,
                    (Hard, false) | (Normal, true) => Easy,
                };
            }
        }
        if self.screen == Screen::Settings {
            self.save.store();
        }
    }

    /// Right after the last hit the player still presses fire: do not take it for "again".
    fn menu_ready(&self) -> bool {
        self.screen != Screen::GameOver || self.screen_age > 0.8
    }

    fn escape(&mut self, event_loop: &ActiveEventLoop) {
        match self.screen {
            // A browser tab has no "quit".
            Screen::Main if cfg!(target_arch = "wasm32") => {}
            Screen::Main => self.activate(Action::Quit, false, event_loop),
            Screen::Settings => self.activate(Action::Back, false, event_loop),
            Screen::Playing => self.show(Screen::Paused),
            Screen::Paused => self.activate(Action::Resume, false, event_loop),
            Screen::GameOver => self.activate(Action::ToMain, false, event_loop),
        }
    }

    fn key(&mut self, event: KeyEvent, event_loop: &ActiveEventLoop) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let down = event.state == ElementState::Pressed;
        if down {
            self.unlock_audio();
        }
        if self.screen == Screen::Playing {
            match code {
                KeyCode::ArrowLeft | KeyCode::KeyA => self.keys.left = down,
                KeyCode::ArrowRight | KeyCode::KeyD => self.keys.right = down,
                // A repeat is a key held since the menu: only a new press fires.
                KeyCode::Space if !event.repeat => self.keys.fire = down,
                _ => {}
            }
        }
        if !down || event.repeat {
            return;
        }
        match code {
            KeyCode::Escape => return self.escape(event_loop),
            KeyCode::KeyF => return self.toggle_fullscreen(),
            KeyCode::KeyP if self.screen == Screen::Playing => return self.show(Screen::Paused),
            KeyCode::KeyS if self.screen == Screen::Main => {
                return self.activate(Action::Settings, false, event_loop);
            }
            KeyCode::KeyQ if self.screen == Screen::Paused => {
                return self.activate(Action::ToMain, false, event_loop);
            }
            _ => {}
        }
        let rows = self.menu();
        if rows.is_empty() || !self.menu_ready() {
            return;
        }
        let (action, row) = &rows[self.selected];
        let has_value = !row.value.is_empty();
        match code {
            KeyCode::ArrowUp => self.selected = (self.selected + rows.len() - 1) % rows.len(),
            KeyCode::ArrowDown => self.selected = (self.selected + 1) % rows.len(),
            KeyCode::Space | KeyCode::Enter => self.activate(*action, false, event_loop),
            KeyCode::ArrowRight if has_value => self.activate(*action, false, event_loop),
            KeyCode::ArrowLeft if has_value => self.activate(*action, true, event_loop),
            _ => {}
        }
    }

    fn point(&mut self, x: f64, y: f64) {
        if let Some(gfx) = &*self.gfx.borrow() {
            self.pointer = gfx.to_world(x, y);
        }
        let rows = self.menu().len();
        if let Some(row) = scene::row_at(self.menu_top(), rows, self.pointer.0, self.pointer.1) {
            self.selected = row;
        }
    }

    fn press(&mut self, down: bool, event_loop: &ActiveEventLoop) {
        self.pointer_down = down;
        if !down {
            return;
        }
        self.unlock_audio();
        let (x, y) = self.pointer;
        if self.screen == Screen::Playing {
            let (bx, by) = scene::PAUSE_BUTTON;
            if self.touch && (x - bx).hypot(y - by) < 45.0 {
                self.show(Screen::Paused);
            }
            return;
        }
        let rows = self.menu();
        if let Some(row) = scene::row_at(self.menu_top(), rows.len(), x, y)
            && self.menu_ready()
        {
            self.activate(rows[row].0, false, event_loop);
        }
    }

    /// Browsers allow sound only after a key press or a click; elsewhere it starts at once.
    fn unlock_audio(&mut self) {
        self.audio.get_or_insert_with(Audio::start);
    }

    fn sound(&self, sound: Sound, pan: f32) {
        if let Some(audio) = &self.audio {
            audio.play(sound, pan);
        }
    }

    fn toggle_fullscreen(&self) {
        if let Some(window) = &self.window {
            let full = window.fullscreen().is_none().then_some(Fullscreen::Borderless(None));
            window.set_fullscreen(full);
        }
    }

    fn advance(&mut self, dt: f32) {
        self.time += dt;
        self.screen_age += dt;
        let demo = self.is_demo();
        if demo {
            self.game.update(dt, self.game.autopilot());
        } else if self.screen == Screen::Playing {
            let axis = self.keys.right as i8 - self.keys.left as i8;
            let input = Input {
                axis: axis as f32,
                target: self.pointer_down.then_some(self.pointer.0),
                fire: self.keys.fire || self.pointer_down,
            };
            self.game.update(dt, input);
        }

        for event in std::mem::take(&mut self.game.events) {
            self.fx.on_event(&event, &self.game);
            if !demo {
                self.sound_of(&event);
                if matches!(event, Event::GameOver) {
                    self.keep_high_score();
                    self.show(Screen::GameOver);
                }
            }
        }
        if demo && self.game.over {
            self.game = Game::new(seed(), Difficulty::Normal);
        }
        if self.screen != Screen::Paused {
            self.fx.update(dt, &self.game);
        }

        if let Some(audio) = &self.audio {
            let volume = self.save.volume as f32 / 10.0;
            audio.mix(Mix {
                theme: if demo { 0 } else { self.game.theme() },
                intensity: if demo { 0.3 } else { self.game.intensity() },
                drums: !demo && self.screen != Screen::GameOver,
                muffled: self.screen == Screen::Paused || self.screen == Screen::Settings,
                sound_volume: if self.save.sound { volume } else { 0.0 },
                music_volume: if self.save.music { volume } else { 0.0 },
            });
        }
    }

    fn sound_of(&self, event: &Event) {
        let pan = |x: f32| x / W * 2.0 - 1.0;
        let here = pan(self.game.x);
        match *event {
            Event::PlayerShot => self.sound(Sound::PlayerShot, here),
            Event::EnemyShot { x } => self.sound(Sound::EnemyShot, pan(x)),
            Event::EnemyHit { x, .. } => self.sound(Sound::EnemyHit, pan(x)),
            Event::Kill { enemy, .. } if enemy.kind == Kind::Boss => {
                self.sound(Sound::BossExplosion, pan(enemy.x));
            }
            Event::Kill { enemy, .. } => self.sound(Sound::Explosion, pan(enemy.x)),
            Event::PlayerHit => self.sound(Sound::PlayerHit, here),
            Event::ShieldHit => self.sound(Sound::ShieldHit, here),
            Event::BonusTaken { .. } => self.sound(Sound::Bonus, here),
            Event::WaveClear => self.sound(Sound::WaveClear, 0.0),
            Event::WaveStart => {}
            Event::GameOver => self.sound(Sound::GameOver, 0.0),
        }
    }

    fn draw(&mut self) {
        let rows: Vec<Row> = self.menu().into_iter().map(|(_, row)| row).collect();
        let (top, demo) = (self.menu_top(), self.is_demo());
        let c = &mut self.canvas;
        c.shapes.clear();
        scene::draw_field(c, &self.game, &self.fx, self.time);
        if !demo {
            scene::draw_hud(c, &self.game, &self.fx, self.save.high_score);
        }
        match self.screen {
            Screen::Main => scene::draw_shade(c, 0.75),
            Screen::Playing => {}
            Screen::Settings | Screen::Paused | Screen::GameOver => scene::draw_shade(c, 0.72),
        }
        let middle = W / 2.0;
        let heading = |c: &mut Canvas, text: &str, y: f32, size: f32, color: [f32; 3]| {
            c.text(text, middle, y, size, Align::Center, color.map(|v| v * 1.7), 1.0);
        };
        match self.screen {
            Screen::Main => {
                scene::draw_title(c, self.time, self.save.effects);
                let high = format!("HIGH SCORE {:06}", self.save.high_score);
                heading(c, &high, 366.0, 22.0, scene::YELLOW);
                let help = "ARROWS: MOVE   SPACE: FIRE   ESC: PAUSE   F: FULL SCREEN";
                c.text(help, middle, H - 50.0, 13.0, Align::Center, scene::CYAN, 0.8);
            }
            Screen::Settings => heading(c, "SETTINGS", 130.0, 60.0, scene::CYAN),
            Screen::Paused => heading(c, "PAUSED", 250.0, 72.0, scene::YELLOW),
            Screen::GameOver => {
                heading(c, "GAME OVER", 200.0, 80.0, scene::RED);
                let score = self.game.score;
                heading(c, &format!("SCORE {score}"), 318.0, 30.0, scene::GREEN);
                if score > 0 && score == self.save.high_score {
                    heading(c, "NEW HIGH SCORE!", 364.0, 20.0, scene::YELLOW);
                }
            }
            Screen::Playing if self.touch => scene::draw_pause_button(c),
            Screen::Playing => {}
        }
        scene::draw_menu(c, &rows, self.selected, top, self.time);
        if self.save.show_fps {
            let text = format!("{:.0} FPS", 1.0 / self.frame_time);
            c.text(&text, W - 30.0, H - 36.0, 14.0, Align::Right, scene::ORANGE, 1.0);
        }
    }

    /// Returns false when nothing was shown.
    fn frame(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.frame_time += (elapsed.max(1e-4) - self.frame_time) * 0.05;
        // After a long stall, such as a hidden browser tab, continue instead of catching up.
        self.advance(elapsed.min(0.1));
        self.draw();
        let beat = self.audio.as_ref().map_or(0.0, Audio::beat);
        let globals = self.fx.globals(self.time, beat, self.game.x);
        let mut gfx = self.gfx.borrow_mut();
        gfx.as_mut().is_some_and(|gfx| gfx.render(globals, &self.canvas.shapes))
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Neon Invaders")
            .with_inner_size(winit::dpi::LogicalSize::new(W, H));
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use winit::platform::web::WindowAttributesExtWebSys;
            attributes.with_append(true)
        };
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(e) => {
                report(&format!("Neon Invaders cannot start: {e}"));
                return event_loop.exit();
            }
        };
        self.window = Some(window.clone());
        if cfg!(not(target_arch = "wasm32")) {
            self.unlock_audio();
        }

        let slot = self.gfx.clone();
        let init = async move {
            match Gfx::new(window.clone()).await {
                Ok(gfx) => {
                    *slot.borrow_mut() = Some(gfx);
                    report("");
                    window.request_redraw();
                }
                Err(e) => report(&format!("Neon Invaders cannot start: {e}")),
            }
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(init);
        #[cfg(not(target_arch = "wasm32"))]
        {
            pollster::block_on(init);
            if self.gfx.borrow().is_none() {
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.keep_high_score();
                event_loop.exit();
            }
            WindowEvent::Focused(false) => {
                self.keys = Keys::default();
                self.pointer_down = false;
                if self.screen == Screen::Playing {
                    self.show(Screen::Paused);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => self.key(event, event_loop),
            WindowEvent::CursorMoved { position, .. } => self.point(position.x, position.y),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                self.press(state == ElementState::Pressed, event_loop);
            }
            WindowEvent::Touch(touch) => {
                self.touch = true;
                self.point(touch.location.x, touch.location.y);
                match touch.phase {
                    TouchPhase::Started => self.press(true, event_loop),
                    TouchPhase::Moved => {}
                    TouchPhase::Ended | TouchPhase::Cancelled => self.press(false, event_loop),
                }
            }
            WindowEvent::RedrawRequested => {
                let shown = self.frame();
                // Without a frame there is no vsync to wait for: do not spin.
                if !shown && cfg!(not(target_arch = "wasm32")) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

/// Shows a message over the page in a browser; elsewhere it goes to the log.
fn report(message: &str) {
    if !message.is_empty() {
        log::error!("{message}");
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(element) =
        web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("message"))
    {
        element.set_text_content(Some(message));
    }
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Info);
    }
    #[cfg(not(target_arch = "wasm32"))]
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let event_loop = EventLoop::new().expect("the system has no display");
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(App::new());
    }
    #[cfg(not(target_arch = "wasm32"))]
    event_loop.run_app(&mut App::new()).expect("the event loop failed");
}
