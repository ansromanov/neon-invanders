//! Turns the game state into shapes, and keeps the purely visual state: particles, shake,
//! shockwaves and floating text.

use crate::art::{self, Bitmap};
use crate::game::{BonusKind, Enemy, Event, Game, H, Kind, Mode, PLAYER_Y, Rng, Shot, W};
use crate::gfx::{Globals, Shape};

type Color = [f32; 3];

// Linear RGB; the brightness for bloom is added where a color is used.
pub const WHITE: Color = [1.0, 1.0, 1.0];
pub const GREEN: Color = [0.04, 1.0, 0.03];
pub const PINK: Color = [1.0, 0.02, 0.32];
pub const CYAN: Color = [0.02, 0.8, 1.0];
pub const PURPLE: Color = [0.38, 0.06, 1.0];
pub const YELLOW: Color = [1.0, 0.75, 0.04];
pub const ORANGE: Color = [1.0, 0.28, 0.02];
pub const RED: Color = [1.0, 0.03, 0.06];

/// Sun and floor: magenta, then teal, then ember.
const THEMES: [Color; 3] = [[1.0, 0.07, 0.42], [0.04, 0.55, 0.85], [1.0, 0.16, 0.05]];

const CELL: f32 = 3.6;
const BOSS_CELL: f32 = 7.6;
const MAX_PARTICLES: usize = 20_000;

fn enemy_color(kind: Kind) -> Color {
    match kind {
        Kind::Squid => CYAN,
        Kind::Crab => PINK,
        Kind::Octopus => GREEN,
        Kind::Elite => ORANGE,
        Kind::Boss => RED,
    }
}

pub fn bonus_color(kind: BonusKind) -> Color {
    match kind {
        BonusKind::ExtraLife => CYAN,
        BonusKind::Freeze => YELLOW,
        BonusKind::TripleShot => PURPLE,
        BonusKind::Shield => PINK,
        BonusKind::RapidFire => GREEN,
    }
}

fn bonus_name(kind: BonusKind) -> &'static str {
    match kind {
        BonusKind::ExtraLife => "+1 LIFE",
        BonusKind::Freeze => "FREEZE",
        BonusKind::TripleShot => "TRIPLE SHOT",
        BonusKind::Shield => "SHIELD",
        BonusKind::RapidFire => "RAPID FIRE",
    }
}

fn times(c: Color, k: f32) -> Color {
    c.map(|v| v * k)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Positions of the lit cells relative to the center, and whether a cell is an accent.
fn cells(bitmap: Bitmap, size: f32) -> impl Iterator<Item = (f32, f32, bool)> {
    let (w, h) = (bitmap[0].len() as f32, bitmap.len() as f32);
    bitmap.iter().enumerate().flat_map(move |(y, row)| {
        row.bytes().enumerate().filter(|(_, c)| *c != b'.').map(move |(x, c)| {
            let at = |i: usize, n: f32| (i as f32 - (n - 1.0) / 2.0) * size;
            (at(x, w), at(y, h), c == b'o')
        })
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// List of shapes for one frame.
#[derive(Default)]
pub struct Canvas {
    pub shapes: Vec<Shape>,
}

impl Canvas {
    fn push(&mut self, pos: [f32; 2], half: [f32; 2], radius: f32, color: Color, alpha: f32) {
        let [r, g, b] = times(color, alpha);
        self.shapes.push(Shape {
            pos,
            half,
            turn: [1.0, 0.0],
            radius,
            stroke: 0.0,
            color: [r, g, b, alpha],
            soft: 0.0,
        });
    }

    /// Changes the shape that was added last.
    fn last(&mut self) -> &mut Shape {
        self.shapes.last_mut().expect("called right after push")
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, alpha: f32) {
        self.push([x + w / 2.0, y + h / 2.0], [w / 2.0, h / 2.0], h.min(6.0) / 2.0, color, alpha);
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, color: Color, alpha: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy).max(1e-3);
        let r = width / 2.0;
        let middle = [(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0];
        self.push(middle, [length / 2.0 + r, r], r, color, alpha);
        self.last().turn = [dx / length, dy / length];
    }

    /// Additive light around a point.
    fn glow(&mut self, x: f32, y: f32, size: f32, color: Color) {
        self.push([x, y], [0.0, 0.0], 0.0, color, 1.0);
        let shape = self.last();
        shape.soft = size;
        shape.color[3] = 0.0;
    }

    fn ring(&mut self, x: f32, y: f32, r: f32, width: f32, color: Color, alpha: f32) {
        self.push([x, y], [r, r], r, color, alpha);
        self.last().stroke = width;
    }

    fn bitmap(&mut self, bitmap: Bitmap, x: f32, y: f32, size: f32, color: Color, accent: Color) {
        for (dx, dy, is_accent) in cells(bitmap, size) {
            let half = size * 0.44;
            let color = if is_accent { accent } else { color };
            self.push([x + dx, y + dy], [half, half], size * 0.2, color, 1.0);
        }
    }

    /// `size` is the height of a letter; `y` is its top.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        align: Align,
        color: Color,
        alpha: f32,
    ) {
        let unit = size / 6.0;
        let advance = 6.0 * unit;
        let width = text.chars().count() as f32 * advance - 2.0 * unit;
        let mut x = match align {
            Align::Left => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        };
        for c in text.chars() {
            for line in art::glyph(c.to_ascii_uppercase()).unwrap_or("").split(' ') {
                let at = |p: &[u8; 2]| {
                    (x + (p[0] - b'0') as f32 * unit, y + (p[1] - b'0') as f32 * unit)
                };
                let points: Vec<_> = line.as_bytes().as_chunks().0.iter().map(at).collect();
                for pair in points.windows(2) {
                    self.line(pair[0], pair[1], unit * 0.62, color, alpha);
                }
            }
            x += advance;
        }
    }
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    size: f32,
    color: Color,
    age: f32,
    life: f32,
    turn: f32,
    spin: f32,
}

struct Popup {
    text: String,
    x: f32,
    y: f32,
    size: f32,
    color: Color,
    age: f32,
}

#[derive(Default, Clone, Copy)]
struct Shock {
    x: f32,
    y: f32,
    age: f32,
    strength: f32,
}

pub struct Fx {
    /// The setting that turns off everything that moves or flashes for show.
    pub enabled: bool,
    particles: Vec<Particle>,
    popups: Vec<Popup>,
    shocks: [Shock; 4],
    next_shock: usize,
    shake: f32,
    hit: f32,
    banner: Option<(String, Color, f32)>,
    tint: Color,
    rng: Rng,
}

impl Fx {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            particles: Vec::with_capacity(MAX_PARTICLES),
            popups: Vec::new(),
            shocks: Default::default(),
            next_shock: 0,
            shake: 0.0,
            hit: 0.0,
            banner: None,
            tint: THEMES[0],
            rng: Rng::new(4321),
        }
    }

    fn shock(&mut self, x: f32, y: f32, strength: f32) {
        self.shocks[self.next_shock] = Shock { x, y, age: 0.0, strength };
        self.next_shock = (self.next_shock + 1) % self.shocks.len();
    }

    fn burst(&mut self, x: f32, y: f32, count: usize, speed: f32, color: Color) {
        for _ in 0..count {
            let angle = self.rng.range(0.0, std::f32::consts::TAU);
            let v = speed * self.rng.range(0.15, 1.0);
            self.particle(x, y, angle.cos() * v, angle.sin() * v, 1.6, color, 0.7);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn particle(&mut self, x: f32, y: f32, vx: f32, vy: f32, size: f32, color: Color, life: f32) {
        if self.particles.len() < MAX_PARTICLES {
            let life = life * self.rng.range(0.6, 1.4);
            let spin = self.rng.range(-9.0, 9.0);
            self.particles.push(Particle {
                x,
                y,
                vx,
                vy,
                size,
                color,
                age: 0.0,
                life,
                turn: 0.0,
                spin,
            });
        }
    }

    /// Breaks a sprite into its own cells.
    fn shatter(&mut self, bitmap: Bitmap, x: f32, y: f32, size: f32, color: Color, force: f32) {
        for (dx, dy, accent) in cells(bitmap, size) {
            let (jx, jy) = (self.rng.range(-70.0, 70.0), self.rng.range(-90.0, 50.0));
            let k = force * self.rng.range(4.0, 9.0) / size * CELL;
            let color = if accent { YELLOW } else { color };
            let (vx, vy) = (dx * k + jx * force, dy * k + jy * force);
            self.particle(x + dx, y + dy, vx, vy, size * 0.44, color, 0.9);
        }
    }

    pub fn on_event(&mut self, event: &Event, game: &Game) {
        match *event {
            Event::WaveStart => {
                let boss = game.boss().is_some();
                let (text, color) = if boss {
                    ("WARNING! BOSS".to_string(), RED)
                } else {
                    (format!("WAVE {}", game.wave), CYAN)
                };
                self.banner = Some((text, color, 0.0));
            }
            Event::WaveClear => self.banner = Some(("WAVE CLEAR".to_string(), GREEN, 0.0)),
            Event::Kill { enemy, score } => self.popups.push(Popup {
                text: score.to_string(),
                x: enemy.x,
                y: enemy.y,
                size: 13.0 + 2.0 * game.multiplier() as f32,
                color: mix(YELLOW, PINK, (game.multiplier() - 1) as f32 / 7.0),
                age: 0.0,
            }),
            Event::BonusTaken { kind, x, y } => self.popups.push(Popup {
                text: bonus_name(kind).to_string(),
                x,
                y: y - 40.0,
                size: 18.0,
                color: bonus_color(kind),
                age: 0.0,
            }),
            _ => {}
        }
        if !self.enabled {
            return;
        }
        match *event {
            Event::EnemyHit { x, y } => self.burst(x, y, 6, 180.0, YELLOW),
            Event::Kill { enemy: e, .. } => {
                let bitmap = art::enemy(e.kind, 0);
                let color = enemy_color(e.kind);
                if e.kind == Kind::Boss {
                    self.shatter(bitmap, e.x, e.y, BOSS_CELL, color, 2.2);
                    self.burst(e.x, e.y, 900, 900.0, ORANGE);
                    self.burst(e.x, e.y, 500, 500.0, YELLOW);
                    self.shock(e.x, e.y, 90.0);
                    self.shake = 26.0;
                } else {
                    self.shatter(bitmap, e.x, e.y, CELL, color, 1.0);
                    self.burst(e.x, e.y, 14, 320.0, color);
                    self.shock(e.x, e.y, if e.kind == Kind::Elite { 22.0 } else { 9.0 });
                    self.shake = self.shake.max(3.0);
                }
            }
            Event::PlayerHit => {
                self.burst(game.x, PLAYER_Y, 260, 620.0, CYAN);
                self.burst(game.x, PLAYER_Y, 120, 380.0, ORANGE);
                self.shock(game.x, PLAYER_Y, 60.0);
                self.shake = 18.0;
                self.hit = 1.0;
            }
            Event::ShieldHit => {
                self.burst(game.x, PLAYER_Y, 90, 420.0, PINK);
                self.shock(game.x, PLAYER_Y, 30.0);
                self.shake = 6.0;
            }
            Event::BonusTaken { kind, x, y } => {
                self.burst(x, y, 70, 380.0, bonus_color(kind));
                self.shock(x, y, 20.0);
            }
            Event::GameOver => {
                self.shatter(art::SHIP, game.x, PLAYER_Y, CELL, CYAN, 2.0);
                self.shock(game.x, PLAYER_Y, 80.0);
                self.shake = 24.0;
                self.hit = 1.0;
            }
            _ => {}
        }
    }

    pub fn update(&mut self, dt: f32, game: &Game) {
        let drag = (-1.8 * dt).exp();
        for p in &mut self.particles {
            p.age += dt;
            p.vx *= drag;
            p.vy = p.vy * drag + 130.0 * dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.turn += p.spin * dt;
        }
        self.particles.retain(|p| p.age < p.life);
        for p in &mut self.popups {
            p.age += dt;
            p.y -= 45.0 * dt;
        }
        self.popups.retain(|p| p.age < 0.9);
        for s in &mut self.shocks {
            s.age += dt;
            if s.age > 2.0 {
                s.strength = 0.0;
            }
        }
        self.shake *= (-7.0 * dt).exp();
        self.hit *= (-3.0 * dt).exp();
        if let Some((_, _, age)) = &mut self.banner {
            *age += dt;
            if *age > 2.2 {
                self.banner = None;
            }
        }
        self.tint = mix(self.tint, THEMES[game.theme()], 1.0 - (-1.2 * dt).exp());

        if self.enabled && !game.over {
            // Engine flames; the expected count per second does not depend on the frame rate.
            for side in [-14.0, 14.0] {
                if self.rng.f() < dt * 90.0 {
                    let (jx, vy) = (self.rng.range(-18.0, 18.0), self.rng.range(120.0, 260.0));
                    let color = mix(PINK, ORANGE, self.rng.f());
                    self.particle(game.x + side, PLAYER_Y + 17.0, jx, vy, 1.7, color, 0.25);
                }
            }
        }
    }

    pub fn globals(&mut self, time: f32, beat: f32, player_x: f32) -> Globals {
        let shake = if self.enabled { self.shake } else { 0.0 };
        let [r, g, b] = self.tint;
        Globals {
            view: [0.0, 0.0, 0.0, time],
            fx: [
                self.rng.range(-1.0, 1.0) * shake,
                self.rng.range(-1.0, 1.0) * shake,
                self.hit,
                if self.enabled { beat } else { 0.0 },
            ],
            tint: [r, g, b, player_x / W * 2.0 - 1.0],
            misc: [0.0; 4],
            shocks: self.shocks.map(|s| [s.x, s.y, s.age, s.strength]),
        }
    }
}

pub fn draw_field(c: &mut Canvas, game: &Game, fx: &Fx, time: f32) {
    let frozen = game.time_left(BonusKind::Freeze) > 0.0;

    for b in &game.bonuses {
        let color = bonus_color(b.kind);
        let bob = (time * 5.0).sin() * 2.0;
        c.glow(b.x, b.y, 46.0, times(color, 0.35));
        c.bitmap(art::bonus(b.kind), b.x, b.y + bob, 11.0, times(color, 1.6), WHITE);
        c.ring(b.x, b.y + bob, 29.0, 1.6, times(color, 1.2), 0.8);
    }

    for e in &game.enemies {
        draw_enemy(c, e, frozen);
    }

    let streak = |c: &mut Canvas, s: &Shot, color: Color, length: f32, width: f32| {
        let speed = s.vx.hypot(s.vy).max(1.0);
        let tail = (s.x - s.vx / speed * length, s.y - s.vy / speed * length);
        c.glow(s.x, s.y, width * 5.0, times(color, 0.16));
        c.line((s.x, s.y), tail, width, times(color, 2.4), 1.0);
        c.line((s.x, s.y), (s.x, s.y), width * 0.7, times(WHITE, 2.5), 1.0);
    };
    let rapid = game.time_left(BonusKind::RapidFire) > 0.0;
    for s in &game.shots {
        streak(c, s, if rapid { GREEN } else { CYAN }, 18.0, 4.0);
    }
    for s in &game.enemy_shots {
        let (color, width) = if s.heavy { (PINK, 7.0) } else { (ORANGE, 5.0) };
        streak(c, s, color, 12.0, width);
    }

    for p in &fx.particles {
        let left = 1.0 - p.age / p.life;
        let size = p.size * (0.4 + 0.6 * left);
        c.push([p.x, p.y], [size, size], size * 0.4, times(p.color, 0.6 + 2.2 * left), left);
        let shape = c.last();
        shape.turn = [p.turn.cos(), p.turn.sin()];
        shape.color[3] *= 0.4;
    }

    // The ship blinks while it cannot be hit.
    let visible = game.invulnerable == 0.0 || (time * 16.0).sin() > -0.2;
    if !game.over && visible {
        c.glow(game.x, PLAYER_Y, 70.0, times(CYAN, 0.12));
        c.bitmap(art::SHIP, game.x, PLAYER_Y, CELL, times(CYAN, 1.5), times(YELLOW, 2.2));
    }
    let shield = game.time_left(BonusKind::Shield);
    if shield > 0.0 && (shield > 2.0 || (time * 14.0).sin() > 0.0) {
        c.ring(game.x, PLAYER_Y, 36.0 + (time * 6.0).sin(), 2.4, times(PINK, 2.0), 0.9);
        c.glow(game.x, PLAYER_Y, 54.0, times(PINK, 0.22));
    }

    for p in &fx.popups {
        let alpha = (1.0 - p.age / 0.9).min(0.5) * 2.0;
        let x = p.x.clamp(80.0, W - 80.0);
        c.text(&p.text, x, p.y, p.size, Align::Center, times(p.color, 1.5), alpha);
    }
}

fn draw_enemy(c: &mut Canvas, e: &Enemy, frozen: bool) {
    let boss = e.kind == Kind::Boss;
    let size = if boss { BOSS_CELL } else { CELL };
    let mut color = enemy_color(e.kind);
    if frozen {
        color = mix(color, [0.25, 0.6, 1.0], 0.75);
    }
    let pulse = if e.mode == Mode::Diving { 2.6 } else { 1.5 };
    let (color, accent) = if e.flash > 0.0 {
        (times(WHITE, 3.0), times(WHITE, 3.0))
    } else {
        (times(color, pulse), times(YELLOW, 2.0))
    };
    let frame = (e.age * if boss { 3.0 } else { 2.0 }) as usize;
    if boss {
        c.glow(e.x, e.y, 190.0, times(RED, 0.14));
    }
    c.bitmap(art::enemy(e.kind, frame), e.x, e.y, size, color, accent);
}

pub fn draw_hud(c: &mut Canvas, game: &Game, fx: &Fx, high_score: u32) {
    let high = high_score.max(game.score);
    c.text(&format!("{:06}", game.score), 30.0, 24.0, 26.0, Align::Left, times(GREEN, 1.4), 1.0);
    c.text(&format!("HI {high:06}"), W / 2.0, 24.0, 18.0, Align::Center, times(YELLOW, 1.0), 0.9);
    let wave = format!("WAVE {}", game.wave);
    c.text(&wave, W - 30.0, 24.0, 26.0, Align::Right, times(CYAN, 1.2), 1.0);
    for i in 0..game.lives {
        c.bitmap(art::HEART, 42.0 + i as f32 * 30.0, 72.0, 3.2, times(RED, 1.6), WHITE);
    }

    if game.multiplier() > 1 {
        let color = mix(YELLOW, PINK, (game.multiplier() - 1) as f32 / 7.0);
        let text = format!("X{}", game.multiplier());
        c.text(&text, W - 30.0, 62.0, 24.0, Align::Right, times(color, 1.7), 1.0);
        let width = 90.0 * game.combo_fraction();
        c.rect(W - 30.0 - width, 96.0, width, 4.0, times(color, 1.4), 1.0);
    }

    if let Some(boss) = game.boss() {
        let part = boss.hp as f32 / boss.max_hp as f32;
        c.rect(W / 2.0 - 250.0, 58.0, 500.0, 10.0, times(RED, 0.12), 0.9);
        c.rect(W / 2.0 - 250.0, 58.0, 500.0 * part, 10.0, times(RED, 1.8), 1.0);
    }

    let mut y = H - 34.0;
    for kind in BonusKind::ALL {
        let left = game.time_left(kind);
        if left > 0.0 {
            let color = bonus_color(kind);
            c.bitmap(art::bonus(kind), 46.0, y + 3.0, 7.0, times(color, 1.4), WHITE);
            c.rect(74.0, y, 110.0, 6.0, times(color, 0.12), 0.9);
            c.rect(74.0, y, 110.0 * left / kind.duration(), 6.0, times(color, 1.5), 1.0);
            y -= 28.0;
        }
    }

    if let Some((text, color, age)) = &fx.banner {
        let alpha = (age * 5.0).min(1.0) * ((2.2 - age) * 2.5).clamp(0.0, 1.0);
        let size = 58.0 + 26.0 * (-age * 7.0).exp();
        c.text(text, W / 2.0, 400.0 - size / 2.0, size, Align::Center, times(*color, 1.7), alpha);
    }
}

pub const TITLE_Y: f32 = 120.0;

/// The game title; now and then one tube flickers like a tired sign.
pub fn draw_title(c: &mut Canvas, time: f32, flicker: bool) {
    let blink = flicker && (time * 0.37).fract() < 0.05 && (time * 23.0).sin() > 0.0;
    c.text("NEON", W / 2.0, TITLE_Y, 88.0, Align::Center, times(GREEN, 1.7), 1.0);
    let glow = if blink { 0.35 } else { 1.8 };
    c.text("INVADERS", W / 2.0, TITLE_Y + 112.0, 88.0, Align::Center, times(PINK, glow), 1.0);
}

pub struct Row {
    pub label: &'static str,
    pub value: String,
}

const ROW_HEIGHT: f32 = 46.0;

/// Row under a pointer, for a menu drawn by `draw_menu` with the same `top`.
pub fn row_at(top: f32, rows: usize, x: f32, y: f32) -> Option<usize> {
    let row = ((y - top) / ROW_HEIGHT + 0.3).floor();
    let inside = (x - W / 2.0).abs() < 320.0 && row >= 0.0 && row < rows as f32;
    inside.then_some(row as usize)
}

pub fn draw_menu(c: &mut Canvas, rows: &[Row], selected: usize, top: f32, time: f32) {
    for (i, row) in rows.iter().enumerate() {
        let y = top + i as f32 * ROW_HEIGHT;
        let active = i == selected;
        let color =
            if active { times(CYAN, 1.6 + 0.4 * (time * 5.0).sin()) } else { times(PURPLE, 1.1) };
        let mut draw =
            |text: &str, x: f32, align: Align| c.text(text, x, y, 23.0, align, color, 1.0);
        if row.value.is_empty() {
            draw(row.label, W / 2.0, Align::Center);
            if active {
                let half = row.label.len() as f32 * 11.5 + 30.0;
                draw(">", W / 2.0 - half, Align::Center);
                draw("<", W / 2.0 + half, Align::Center);
            }
        } else {
            draw(row.label, W / 2.0 - 250.0, Align::Left);
            draw(&row.value, W / 2.0 + 250.0, Align::Right);
        }
    }
}

/// Darkens the field so that text over it is easy to read.
pub fn draw_shade(c: &mut Canvas, alpha: f32) {
    c.push([W / 2.0, H / 2.0], [W * 3.0, H * 3.0], 0.0, [0.0; 3], alpha);
}

/// Pause button for touch screens.
pub const PAUSE_BUTTON: (f32, f32) = (W - 46.0, 140.0);

pub fn draw_pause_button(c: &mut Canvas) {
    let (x, y) = PAUSE_BUTTON;
    for side in [-7.0, 7.0] {
        c.line((x + side, y - 10.0), (x + side, y + 10.0), 6.0, times(CYAN, 1.0), 0.8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Difficulty;

    #[test]
    fn a_whole_game_draws_only_finite_shapes() {
        let mut game = Game::new(5, Difficulty::Normal);
        let mut fx = Fx::new(true);
        let mut canvas = Canvas::default();
        let mut most = 0;
        for frame in 0..60 * 120 {
            let time = frame as f32 / 60.0;
            game.update(1.0 / 60.0, game.autopilot());
            for event in std::mem::take(&mut game.events) {
                fx.on_event(&event, &game);
            }
            fx.update(1.0 / 60.0, &game);
            canvas.shapes.clear();
            draw_field(&mut canvas, &game, &fx, time);
            draw_hud(&mut canvas, &game, &fx, 0);
            most = most.max(canvas.shapes.len());
            for s in &canvas.shapes {
                let numbers: &[f32] = bytemuck::cast_slice(std::slice::from_ref(s));
                assert!(numbers.iter().all(|v| v.is_finite()));
            }
        }
        assert!(most > 2000);
        assert!(fx.particles.len() <= MAX_PARTICLES);
    }

    #[test]
    fn pointer_finds_menu_rows() {
        let top = 300.0;
        for i in 0..4 {
            let middle = top + i as f32 * ROW_HEIGHT + 11.0;
            assert_eq!(row_at(top, 4, W / 2.0, middle), Some(i));
        }
        assert_eq!(row_at(top, 4, W / 2.0, top - 40.0), None);
        assert_eq!(row_at(top, 4, 10.0, top + 5.0), None);
        assert_eq!(row_at(top, 4, W / 2.0, top + 4.0 * ROW_HEIGHT), None);
    }
}
