//! Game rules. No rendering, audio or clock here: `update` takes the elapsed
//! time and the input, and reports what happened through `events`.

pub const W: f32 = 1280.0;
pub const H: f32 = 720.0;
pub const PLAYER_Y: f32 = H - 60.0;

const EDGE: f32 = 30.0;
const PLAYER_SPEED: f32 = 480.0;
const PLAYER_HALF: (f32, f32) = (18.0, 14.0);
const MAX_LIVES: u32 = 5;
const SHOT_COOLDOWN: f32 = 0.25;
const SHOT_SPEED: f32 = 640.0;
const ENEMY_SHOT_SPEED: f32 = 230.0;
const COLS: usize = 10;
const ROWS: usize = 5;
const DROP: f32 = 24.0;
const BONUS_CHANCE: f32 = 0.15;
const COMBO_WINDOW: f32 = 1.5;
const KILLS_PER_MULTIPLIER: u32 = 5;
const MAX_MULTIPLIER: u32 = 8;
const WAVE_CLEAR_BONUS: u32 = 100;
const WAVE_PAUSE: f32 = 2.5;
const BOSS_EVERY: u32 = 5;
/// Longest simulation step: a player shot moves about 5 units in it, less than any hitbox.
const MAX_STEP: f32 = 1.0 / 120.0;

/// xorshift32: the game needs variety, not quality.
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed | 1)
    }
    /// Uniform in `0.0..1.0`.
    pub fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn index(&mut self, len: usize) -> usize {
        (self.f() * len as f32) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Difficulty {
    Easy,
    Normal,
    Hard,
}

impl Difficulty {
    fn factor(self) -> f32 {
        match self {
            Self::Easy => 0.7,
            Self::Normal => 1.0,
            Self::Hard => 1.5,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Squid,
    Crab,
    Octopus,
    Elite,
    Boss,
}

impl Kind {
    fn score(self) -> u32 {
        match self {
            Self::Octopus => 10,
            Self::Crab => 20,
            Self::Squid => 30,
            Self::Elite => 50,
            Self::Boss => 1000,
        }
    }
    fn half(self) -> (f32, f32) {
        match self {
            Self::Boss => (92.0, 44.0),
            _ => (21.0, 15.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Flying to its place in the formation after a delay in seconds.
    Arriving(f32),
    Formation,
    Diving,
}

#[derive(Clone, Copy, Debug)]
pub struct Enemy {
    pub kind: Kind,
    pub mode: Mode,
    pub x: f32,
    pub y: f32,
    pub hp: u32,
    pub max_hp: u32,
    /// Seconds left of the "just got hit" highlight.
    pub flash: f32,
    /// Time since the enemy appeared.
    pub age: f32,
    col: usize,
    row: usize,
    reload: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BonusKind {
    ExtraLife,
    Freeze,
    TripleShot,
    Shield,
    RapidFire,
}

impl BonusKind {
    pub const ALL: [Self; 5] =
        [Self::ExtraLife, Self::Freeze, Self::TripleShot, Self::Shield, Self::RapidFire];

    pub fn duration(self) -> f32 {
        match self {
            Self::ExtraLife => 0.0,
            Self::Freeze => 4.0,
            Self::TripleShot => 8.0,
            Self::Shield => 8.0,
            Self::RapidFire => 6.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    /// Fired by an elite or a boss.
    pub heavy: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Bonus {
    pub kind: BonusKind,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
    PlayerShot,
    EnemyShot { x: f32 },
    EnemyHit { x: f32, y: f32 },
    Kill { enemy: Enemy, score: u32 },
    PlayerHit,
    ShieldHit,
    BonusTaken { kind: BonusKind, x: f32, y: f32 },
    WaveClear,
    WaveStart,
    GameOver,
}

#[derive(Clone, Copy, Default)]
pub struct Input {
    /// Keyboard direction, -1.0 to 1.0.
    pub axis: f32,
    /// Pointer position to follow.
    pub target: Option<f32>,
    pub fire: bool,
}

pub struct Game {
    pub x: f32,
    pub lives: u32,
    pub score: u32,
    pub wave: u32,
    pub over: bool,
    pub enemies: Vec<Enemy>,
    pub shots: Vec<Shot>,
    pub enemy_shots: Vec<Shot>,
    pub bonuses: Vec<Bonus>,
    pub events: Vec<Event>,
    pub invulnerable: f32,
    pub combo: u32,
    pub combo_left: f32,
    /// Seconds left for each bonus, indexed by `BonusKind`.
    active: [f32; 5],
    difficulty: Difficulty,
    rng: Rng,
    cooldown: f32,
    form_x: f32,
    form_y: f32,
    form_dir: f32,
    drop_left: f32,
    dive_in: f32,
    next_wave_in: Option<f32>,
    slow_motion: f32,
    wave_size: usize,
}

impl Game {
    pub fn new(seed: u32, difficulty: Difficulty) -> Self {
        let mut game = Self {
            x: W / 2.0,
            lives: 3,
            score: 0,
            wave: 0,
            over: false,
            enemies: Vec::new(),
            shots: Vec::new(),
            enemy_shots: Vec::new(),
            bonuses: Vec::new(),
            events: Vec::new(),
            invulnerable: 0.0,
            combo: 0,
            combo_left: 0.0,
            active: [0.0; 5],
            difficulty,
            rng: Rng::new(seed),
            cooldown: 0.0,
            form_x: 0.0,
            form_y: 0.0,
            form_dir: 1.0,
            drop_left: 0.0,
            dive_in: 0.0,
            next_wave_in: None,
            slow_motion: 0.0,
            wave_size: 0,
        };
        game.start_wave();
        game
    }

    #[cfg(test)]
    pub fn at_wave(seed: u32, difficulty: Difficulty, wave: u32) -> Self {
        let mut game = Self::new(seed, difficulty);
        while game.wave < wave {
            game.start_wave();
        }
        game
    }

    pub fn time_left(&self, kind: BonusKind) -> f32 {
        self.active[kind as usize]
    }

    pub fn multiplier(&self) -> u32 {
        (1 + self.combo / KILLS_PER_MULTIPLIER).min(MAX_MULTIPLIER)
    }

    pub fn combo_fraction(&self) -> f32 {
        self.combo_left / COMBO_WINDOW
    }

    pub fn boss(&self) -> Option<&Enemy> {
        self.enemies.iter().find(|e| e.kind == Kind::Boss)
    }

    /// 0.0 for a calm start of a wave, 1.0 when it is nearly over or a boss is here.
    pub fn intensity(&self) -> f32 {
        if self.boss().is_some() {
            return 1.0;
        }
        1.0 - self.enemies.len() as f32 / self.wave_size as f32
    }

    /// Music and palette: waves 1-3, 4-6, then 7 and up; bosses always use the last one.
    pub fn theme(&self) -> usize {
        if self.boss().is_some() { 2 } else { ((self.wave - 1) / 3).min(2) as usize }
    }

    fn start_wave(&mut self) {
        self.wave += 1;
        self.form_x = 0.0;
        self.form_y = 0.0;
        self.form_dir = 1.0;
        self.drop_left = 0.0;
        self.dive_in = 6.0;
        self.enemies.clear();
        if self.wave.is_multiple_of(BOSS_EVERY) {
            self.spawn(Kind::Boss, 0, 0, 60 * (self.wave / BOSS_EVERY));
        } else {
            let elite_chance = match self.wave {
                1 => 0.0,
                w => (0.1 + (w - 2) as f32 * 0.02).min(0.3),
            };
            for row in 0..ROWS {
                for col in 0..COLS {
                    let kind = match row {
                        _ if self.rng.f() < elite_chance => Kind::Elite,
                        0 => Kind::Squid,
                        1 | 2 => Kind::Crab,
                        _ => Kind::Octopus,
                    };
                    self.spawn(kind, col, row, if kind == Kind::Elite { 2 } else { 1 });
                }
            }
        }
        self.wave_size = self.enemies.len();
        self.events.push(Event::WaveStart);
    }

    fn spawn(&mut self, kind: Kind, col: usize, row: usize, hp: u32) {
        let from_left = row.is_multiple_of(2);
        let order = if from_left { COLS - 1 - col } else { col };
        self.enemies.push(Enemy {
            kind,
            mode: Mode::Arriving((ROWS - 1 - row) as f32 * 0.25 + order as f32 * 0.06),
            x: match kind {
                Kind::Boss => W / 2.0,
                _ if from_left => -60.0,
                _ => W + 60.0,
            },
            y: if kind == Kind::Boss { -100.0 } else { 40.0 },
            hp,
            max_hp: hp,
            flash: 0.0,
            age: 0.0,
            col,
            row,
            reload: 2.0,
        });
    }

    pub fn update(&mut self, mut dt: f32, input: Input) {
        while dt > 0.0 && !self.over {
            let real = dt.min(MAX_STEP);
            let scale = if self.slow_motion > 0.0 { 0.3 } else { 1.0 };
            self.slow_motion -= real;
            self.step(real * scale, input);
            dt -= real;
        }
    }

    fn step(&mut self, dt: f32, input: Input) {
        for left in &mut self.active {
            *left = (*left - dt).max(0.0);
        }
        self.invulnerable = (self.invulnerable - dt).max(0.0);
        self.combo_left = (self.combo_left - dt).max(0.0);
        if self.combo_left == 0.0 {
            self.combo = 0;
        }

        self.move_player(dt, input);
        if self.time_left(BonusKind::Freeze) == 0.0 {
            self.move_enemies(dt);
            self.enemy_fire(dt);
        }
        for shot in self.shots.iter_mut().chain(&mut self.enemy_shots) {
            shot.x += shot.vx * dt;
            shot.y += shot.vy * dt;
        }
        let on_screen =
            |s: &Shot| (-20.0..H + 20.0).contains(&s.y) && (-20.0..W + 20.0).contains(&s.x);
        self.shots.retain(on_screen);
        self.enemy_shots.retain(on_screen);
        for bonus in &mut self.bonuses {
            bonus.y += 150.0 * dt;
        }
        self.bonuses.retain(|b| b.y < H + 30.0);

        self.hit_enemies();
        self.hit_player();
        self.take_bonuses();

        let invaded =
            self.enemies.iter().any(|e| e.mode == Mode::Formation && e.y > PLAYER_Y - 60.0);
        if self.lives == 0 || invaded {
            self.lives = 0;
            self.over = true;
            self.events.push(Event::GameOver);
            return;
        }
        match &mut self.next_wave_in {
            Some(left) => {
                *left -= dt;
                if *left <= 0.0 {
                    self.next_wave_in = None;
                    self.start_wave();
                }
            }
            None if self.enemies.is_empty() => {
                self.score += WAVE_CLEAR_BONUS * self.wave;
                self.enemy_shots.clear();
                self.next_wave_in = Some(WAVE_PAUSE);
                self.events.push(Event::WaveClear);
            }
            None => {}
        }
    }

    fn move_player(&mut self, dt: f32, input: Input) {
        let step = match input.target {
            // The pointer may move faster than the keys, but it cannot teleport the ship.
            Some(target) => (target - self.x).clamp(-900.0 * dt, 900.0 * dt),
            None => input.axis * PLAYER_SPEED * dt,
        };
        self.x = (self.x + step).clamp(EDGE, W - EDGE);

        self.cooldown -= dt;
        if input.fire && self.cooldown <= 0.0 {
            let rapid = self.time_left(BonusKind::RapidFire) > 0.0;
            self.cooldown = if rapid { SHOT_COOLDOWN / 3.0 } else { SHOT_COOLDOWN };
            let spread: &[f32] = if self.time_left(BonusKind::TripleShot) > 0.0 {
                &[-0.2, 0.0, 0.2]
            } else {
                &[0.0]
            };
            for side in spread {
                self.shots.push(Shot {
                    x: self.x + side * 60.0,
                    y: PLAYER_Y - 18.0,
                    vx: side * SHOT_SPEED,
                    vy: -SHOT_SPEED,
                    heavy: false,
                });
            }
            self.events.push(Event::PlayerShot);
        }
    }

    fn formation_speed(&self) -> f32 {
        let gone = self.intensity();
        let wave = 1.0 + 0.12 * (self.wave - 1).min(12) as f32;
        // Classic rule: the fewer are left, the faster they march.
        50.0 * wave * (1.0 + 2.5 * gone * gone) * (0.5 + 0.5 * self.difficulty.factor())
    }

    fn move_enemies(&mut self, dt: f32) {
        let speed = self.formation_speed();
        let home_x = |col: usize| W / 2.0 + (col as f32 - (COLS - 1) as f32 / 2.0) * 76.0;
        if self.drop_left > 0.0 {
            let step = (120.0 * dt).min(self.drop_left);
            self.drop_left -= step;
            self.form_y += step;
        } else {
            self.form_x += self.form_dir * speed * dt;
            let at_edge = self.enemies.iter().filter(|e| e.kind != Kind::Boss).any(|e| {
                let x = home_x(e.col) + self.form_x;
                (x > W - EDGE - 21.0 && self.form_dir > 0.0)
                    || (x < EDGE + 21.0 && self.form_dir < 0.0)
            });
            if at_edge {
                self.form_dir = -self.form_dir;
                self.drop_left = DROP;
            }
        }

        let (form_x, form_y, player_x) = (self.form_x, self.form_y, self.x);
        for e in &mut self.enemies {
            e.age += dt;
            e.flash = (e.flash - dt).max(0.0);
            if e.kind == Kind::Boss {
                e.mode = Mode::Formation;
                e.x = W / 2.0 + (e.age * 0.6).sin() * 400.0;
                e.y = (-100.0 + e.age * 130.0).min(170.0) + (e.age * 1.7).sin() * 14.0;
                continue;
            }
            let (hx, hy) = (home_x(e.col) + form_x, 120.0 + e.row as f32 * 50.0 + form_y);
            match &mut e.mode {
                Mode::Arriving(delay) if *delay > 0.0 => *delay -= dt,
                Mode::Arriving(_) => {
                    let (dx, dy) = (hx - e.x, hy - e.y);
                    let (dist, step) = (dx.hypot(dy), 700.0 * dt);
                    if dist <= step {
                        e.mode = Mode::Formation;
                    } else {
                        e.x += dx / dist * step;
                        e.y += dy / dist * step;
                    }
                }
                Mode::Formation => (e.x, e.y) = (hx, hy),
                Mode::Diving => {
                    e.x += (player_x - e.x).clamp(-160.0, 160.0) * dt
                        + (e.age * 5.0).cos() * 170.0 * dt;
                    e.y += 270.0 * dt;
                    if e.y > H + 30.0 {
                        e.y = -30.0;
                        e.mode = Mode::Arriving(0.0);
                    }
                }
            }
        }

        if self.wave > 1 {
            self.dive_in -= dt * self.difficulty.factor();
            if self.dive_in <= 0.0 {
                self.dive_in = (5.0 - 0.3 * self.wave as f32).max(1.5);
                let ready: Vec<usize> = (0..self.enemies.len())
                    .filter(|&i| {
                        let e = &self.enemies[i];
                        e.mode == Mode::Formation && e.kind != Kind::Boss
                    })
                    .collect();
                if !ready.is_empty() {
                    self.enemies[ready[self.rng.index(ready.len())]].mode = Mode::Diving;
                }
            }
        }
    }

    fn enemy_fire(&mut self, dt: f32) {
        // Only the lowest enemy of each column has a clear line of fire.
        let mut lowest = [None::<usize>; COLS];
        for (i, e) in self.enemies.iter().enumerate() {
            if e.mode == Mode::Formation
                && lowest[e.col].is_none_or(|j: usize| self.enemies[j].row < e.row)
            {
                lowest[e.col] = Some(i);
            }
        }
        let rate = 0.1 * self.difficulty.factor() * (1.0 + 0.08 * (self.wave - 1).min(12) as f32);
        for i in lowest.into_iter().flatten() {
            let e = &mut self.enemies[i];
            e.reload -= dt;
            let (x, y) = (e.x, e.y + e.kind.half().1);
            let before = self.enemy_shots.len();
            let mut fire = |vx: f32, vy: f32, heavy: bool| {
                self.enemy_shots.push(Shot { x, y, vx, vy, heavy });
            };
            match e.kind {
                Kind::Boss if e.reload <= 0.0 && e.age > 2.5 => {
                    let rage = 1.0 + (1.0 - e.hp as f32 / e.max_hp as f32);
                    let pace = rage * (0.5 + 0.5 * self.difficulty.factor());
                    // Three attacks, five seconds each: aimed fan, spiral, curtain.
                    match (e.age / 5.0) as u32 % 3 {
                        0 => {
                            let aim = (self.x - x).atan2(PLAYER_Y - y);
                            for k in -2..=2 {
                                let a = aim + k as f32 * 0.2;
                                fire(a.sin() * 300.0, a.cos() * 300.0, true);
                            }
                            e.reload = 1.1 / pace;
                        }
                        1 => {
                            for k in 0..2 {
                                let a = (e.age * 2.3 + k as f32 * 2.1).sin() * 1.2;
                                fire(a.sin() * 220.0, a.cos() * 220.0, true);
                            }
                            e.reload = 0.16 / pace;
                        }
                        _ => {
                            let gap = self.rng.range(-3.0, 3.0).round();
                            for k in -5..=5 {
                                if (k as f32 - gap).abs() > 1.0 {
                                    fire(k as f32 * 62.0, 210.0, false);
                                }
                            }
                            e.reload = 1.3 / pace;
                        }
                    }
                }
                Kind::Boss => {}
                Kind::Elite if self.rng.f() < rate * 3.0 * dt => {
                    if e.reload <= 0.0 {
                        e.reload = 5.0;
                        for vx in [-110.0, 0.0, 110.0] {
                            fire(vx, ENEMY_SHOT_SPEED, true);
                        }
                    } else {
                        fire(0.0, ENEMY_SHOT_SPEED * 1.5, true);
                    }
                }
                Kind::Elite => {}
                _ if self.rng.f() < rate * dt => fire(0.0, ENEMY_SHOT_SPEED, false),
                _ => {}
            }
            if self.enemy_shots.len() > before {
                self.events.push(Event::EnemyShot { x });
            }
        }
    }

    fn hit_enemies(&mut self) {
        let mut shots = std::mem::take(&mut self.shots);
        shots.retain(|shot| {
            let hit = self.enemies.iter().position(|e| {
                let (hw, hh) = e.kind.half();
                (shot.x - e.x).abs() < hw + 3.0 && (shot.y - e.y).abs() < hh + 8.0
            });
            let Some(i) = hit else { return true };
            let e = &mut self.enemies[i];
            let quarter = |hp: u32| (hp * 4).div_ceil(e.max_hp);
            let drops = e.kind == Kind::Boss && quarter(e.hp) != quarter(e.hp - 1);
            e.hp -= 1;
            e.flash = 0.08;
            if e.hp == 0 {
                self.kill(i);
            } else {
                self.events.push(Event::EnemyHit { x: shot.x, y: shot.y });
                if drops {
                    let (x, y) = (e.x, e.y);
                    self.drop_bonus(x, y);
                }
            }
            false
        });
        self.shots = shots;
    }

    fn kill(&mut self, i: usize) {
        let enemy = self.enemies.swap_remove(i);
        self.combo += 1;
        self.combo_left = COMBO_WINDOW;
        let score = enemy.kind.score() * self.multiplier();
        self.score += score;
        if enemy.kind == Kind::Boss {
            self.slow_motion = 0.8;
        }
        self.events.push(Event::Kill { enemy, score });
        if self.rng.f() < BONUS_CHANCE {
            self.drop_bonus(enemy.x, enemy.y);
        }
    }

    fn drop_bonus(&mut self, x: f32, y: f32) {
        let kind = BonusKind::ALL[self.rng.index(BonusKind::ALL.len())];
        self.bonuses.push(Bonus { kind, x: x.clamp(EDGE, W - EDGE), y });
    }

    fn hit_player(&mut self) {
        let near = |x: f32, y: f32, hw: f32, hh: f32| {
            (x - self.x).abs() < PLAYER_HALF.0 + hw && (y - PLAYER_Y).abs() < PLAYER_HALF.1 + hh
        };
        let shots = self.enemy_shots.len();
        self.enemy_shots.retain(|s| !near(s.x, s.y, 2.0, 5.0));
        let mut hit = self.enemy_shots.len() < shots;
        // A diving enemy that rams the ship dies with it.
        if let Some(i) =
            self.enemies.iter().position(|e| e.mode == Mode::Diving && near(e.x, e.y, 16.0, 12.0))
        {
            self.kill(i);
            hit = true;
        }
        if !hit || self.invulnerable > 0.0 {
            return;
        }
        let shield = &mut self.active[BonusKind::Shield as usize];
        if *shield > 0.0 {
            *shield = 0.0;
            self.invulnerable = 0.5;
            self.events.push(Event::ShieldHit);
        } else {
            self.lives -= 1;
            self.invulnerable = 2.0;
            self.slow_motion = 0.5;
            self.combo = 0;
            self.events.push(Event::PlayerHit);
        }
    }

    fn take_bonuses(&mut self) {
        let mut bonuses = std::mem::take(&mut self.bonuses);
        bonuses.retain(|b| {
            let taken = (b.x - self.x).abs() < 36.0 && (b.y - PLAYER_Y).abs() < 28.0;
            if taken {
                self.score += 50;
                if b.kind == BonusKind::ExtraLife {
                    self.lives = (self.lives + 1).min(MAX_LIVES);
                } else {
                    self.active[b.kind as usize] = b.kind.duration();
                }
                self.events.push(Event::BonusTaken { kind: b.kind, x: b.x, y: b.y });
            }
            !taken
        });
        self.bonuses = bonuses;
    }

    /// Plays by itself behind the main menu.
    pub fn autopilot(&self) -> Input {
        let danger = |x: f32| {
            let shots = self.enemy_shots.iter().filter(|s| s.y > PLAYER_Y - 200.0).map(|s| {
                let when = (PLAYER_Y - s.y) / s.vy;
                (s.x + s.vx * when - x).abs()
            });
            let divers = self.enemies.iter().filter(|e| e.mode == Mode::Diving && e.y > 350.0);
            shots.chain(divers.map(|e| (e.x - x).abs() * 0.7)).fold(60.0, f32::min)
        };
        let goal = self
            .bonuses
            .iter()
            .map(|b| b.x)
            .chain(self.enemies.iter().max_by(|a, b| a.y.total_cmp(&b.y)).map(|e| e.x))
            .next()
            .unwrap_or(W / 2.0);
        let score = |x: f32| danger(x) * 20.0 - (x - goal).abs();
        let best = (-4..=4)
            .map(|k| (self.x + k as f32 * 30.0).clamp(EDGE, W - EDGE))
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap_or(self.x);
        let step = best - self.x;
        Input { axis: if step.abs() < 8.0 { 0.0 } else { step.signum() }, target: None, fire: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn game() -> Game {
        Game::new(7, Difficulty::Normal)
    }

    /// A game where nothing but the test can hurt the player.
    fn quiet() -> Game {
        let mut g = game();
        g.active[BonusKind::Freeze as usize] = 1e6;
        g
    }

    fn incoming(g: &Game) -> Shot {
        Shot { x: g.x, y: PLAYER_Y, vx: 0.0, vy: 1.0, heavy: false }
    }

    #[test]
    fn autopilot_plays_whole_games() {
        let mut best = 0;
        for seed in 0..12 {
            for difficulty in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                let mut g = Game::new(seed * 977, difficulty);
                for _ in 0..60 * 60 * 5 {
                    let input = g.autopilot();
                    g.update(DT, input);
                    g.events.clear();
                    assert!((EDGE..=W - EDGE).contains(&g.x));
                    assert!(g.enemies.iter().all(|e| e.x.is_finite() && e.hp > 0));
                    assert!(g.enemy_shots.len() < 500 && g.lives <= MAX_LIVES);
                }
                assert!(g.score > 0);
                best = best.max(g.wave);
            }
        }
        assert!(best > BOSS_EVERY, "no run got past the boss, best wave {best}");
    }

    #[test]
    fn idle_player_loses() {
        let mut g = game();
        for _ in 0..60 * 60 * 10 {
            g.update(DT, Input::default());
        }
        assert!(g.over);
        assert_eq!(g.events.iter().filter(|e| matches!(e, Event::GameOver)).count(), 1);
    }

    #[test]
    fn formation_speeds_up() {
        let mut g = game();
        let full = g.formation_speed();
        g.enemies.truncate(5);
        assert!(g.formation_speed() > full * 2.0);
        g.start_wave();
        assert!(g.formation_speed() > full);
    }

    #[test]
    fn shield_absorbs_one_hit() {
        let mut g = quiet();
        g.active[BonusKind::Shield as usize] = 5.0;
        g.enemy_shots.push(incoming(&g));
        g.update(DT, Input::default());
        assert_eq!((g.lives, g.time_left(BonusKind::Shield)), (3, 0.0));
        g.invulnerable = 0.0;
        g.enemy_shots.push(incoming(&g));
        g.update(DT, Input::default());
        assert_eq!(g.lives, 2);
        // Still blinking after the hit: the next shot does nothing.
        g.enemy_shots.push(incoming(&g));
        g.update(DT, Input::default());
        assert_eq!(g.lives, 2);
    }

    #[test]
    fn weapon_bonuses() {
        let count = |bonus: Option<BonusKind>| {
            let mut g = quiet();
            g.enemies.truncate(1);
            if let Some(b) = bonus {
                g.active[b as usize] = 5.0;
            }
            for _ in 0..30 {
                g.update(DT, Input { fire: true, ..Default::default() });
            }
            g.shots.len()
        };
        let plain = count(None);
        assert_eq!(count(Some(BonusKind::TripleShot)), plain * 3);
        assert!(count(Some(BonusKind::RapidFire)) >= plain * 2);
    }

    #[test]
    fn combo_multiplies_score_and_expires() {
        let mut g = quiet();
        for _ in 0..KILLS_PER_MULTIPLIER {
            g.kill(0);
        }
        assert_eq!(g.multiplier(), 2);
        g.update(COMBO_WINDOW + 0.1, Input::default());
        assert_eq!(g.multiplier(), 1);
    }

    #[test]
    fn boss_every_fifth_wave() {
        let mut g = game();
        for _ in 1..5 {
            assert!(g.boss().is_none());
            g.start_wave();
        }
        assert_eq!((g.wave, g.enemies.len(), g.theme()), (5, 1, 2));
        assert!(g.boss().is_some());
    }

    #[test]
    fn invasion_ends_the_game() {
        let mut g = game();
        g.update(4.0, Input::default());
        g.form_y = 400.0;
        g.update(DT, Input::default());
        assert!(g.over);
    }
}
