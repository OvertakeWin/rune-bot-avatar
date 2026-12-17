use rune::{App, AppSpec, TextStyle, col, color, el, row, text};
use rune_bot_avatar::{AvatarCompositor, AvatarControls, AvatarPose};
use std::cell::Cell;
use std::time::Duration;

const MARK: u32 = 1;
thread_local! {
    static POSES: AvatarControls = Default::default();
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Expression {
    #[default]
    Neutral,
    Happy,
    Angry,
}

#[derive(Clone, Copy)]
enum Action {
    Blink,
    Nod,
    Shake,
}

impl Action {
    fn keys(self) -> &'static [(f32, f32)] {
        match self {
            Self::Blink => &[(0.0, 0.0), (0.09, 1.0), (0.26, 0.0)],
            Self::Nod => &[
                (0.0, 0.0),
                (0.17, 9.0),
                (0.36, -2.0),
                (0.54, 6.0),
                (0.78, 0.0),
            ],
            Self::Shake => &[
                (0.0, 0.0),
                (0.14, -11.0),
                (0.33, 10.0),
                (0.51, -7.0),
                (0.67, 4.0),
                (0.84, 0.0),
            ],
        }
    }
}

impl Expression {
    fn eyes(self) -> [f32; 3] {
        match self {
            Self::Neutral => [1.0, 0.0, 0.0],
            Self::Happy => [0.0, 1.0, 0.0],
            Self::Angry => [0.9, 0.0, 1.0],
        }
    }
}

#[derive(Default)]
struct Spring {
    value: f32,
    velocity: f32,
}

impl Spring {
    fn step(&mut self, target: f32, stiffness: f32, damping: f32, dt: f32, reduced: bool) -> bool {
        if reduced || ((target - self.value).abs() < 0.01 && self.velocity.abs() < 0.05) {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        let steps = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        for _ in 0..steps {
            self.velocity += (stiffness * (target - self.value)
                - 2.0 * stiffness.sqrt() * damping * self.velocity)
                * h;
            self.value += self.velocity * h;
        }
        true
    }
}

#[derive(Default)]
struct Demo {
    expression: Expression,
    pointer: [f32; 2],
    head: [Spring; 2],
    gaze: [Spring; 2],
    hair: Spring,
    transition: Option<(f64, [f32; 3])>,
    action: Option<(Action, f64)>,
    blink: Option<f64>,
    last_frame: Option<f64>,
    reduced: Cell<bool>,
    revision: u32,
}

fn track(t: f32, keys: &[(f32, f32)]) -> f32 {
    for pair in keys.windows(2) {
        let [(a, x), (b, y)] = [pair[0], pair[1]];
        if t < b {
            let u = ((t - a) / (b - a)).clamp(0.0, 1.0);
            return x + (y - x) * u * u * (3.0 - 2.0 * u);
        }
    }
    keys.last().map_or(0.0, |&(_, y)| y)
}

fn poll(demo: &mut Demo, now: f64, tx: &mut rune::Tx) -> bool {
    let dt =
        (now - demo.last_frame.replace(now).unwrap_or(now - 1.0 / 60.0)).clamp(0.0, 0.05) as f32;
    let reduced = demo.reduced.get();
    let mut moving = false;
    for (i, limit) in [[-18.0, 18.0], [-12.0, 8.0]].into_iter().enumerate() {
        let target = if reduced { 0.0 } else { demo.pointer[i] };
        moving |= demo.head[i].step(target.clamp(limit[0], limit[1]), 110.0, 0.8, dt, reduced);
        moving |= demo.gaze[i].step(target, 520.0, 0.85, dt, reduced);
    }
    let mut pose = AvatarPose {
        yaw: demo.head[0].value,
        pitch: demo.head[1].value,
        gaze_yaw: demo.gaze[0].value,
        gaze_pitch: demo.gaze[1].value,
        ..Default::default()
    };
    let [lid, bend, cut] = demo.expression.eyes();
    (pose.lid, pose.bend, pose.cut) = (lid, bend, cut);
    if let Some((start, from)) = demo.transition {
        let t = (now - start).max(0.0) as f32;
        let end = if reduced {
            0.28
        } else {
            match demo.expression {
                Expression::Happy => 1.55,
                Expression::Angry => 1.18,
                Expression::Neutral => 0.28,
            }
        };
        if t < end {
            moving = true;
            pose.lid = track(t, &[(0.0, from[0]), (0.095, 0.0), (0.28, lid)]);
            pose.bend = track(t, &[(0.0, from[1]), (0.095, from[1]), (0.22, bend)]);
            pose.cut = track(t, &[(0.0, from[2]), (0.095, from[2]), (0.24, cut)]);
            if !reduced {
                match demo.expression {
                    Expression::Happy => {
                        pose.y = track(
                            t,
                            &[
                                (0.08, 0.0),
                                (0.24, 0.055),
                                (0.40, 0.0),
                                (0.55, 0.043),
                                (0.70, 0.0),
                            ],
                        );
                        pose.roll = track(
                            t,
                            &[
                                (0.05, 0.0),
                                (0.32, 8.0),
                                (0.72, -6.0),
                                (1.1, 4.0),
                                (1.55, 0.0),
                            ],
                        );
                        pose.squash = track(
                            t,
                            &[
                                (0.0, 0.0),
                                (0.08, -0.06),
                                (0.16, 0.04),
                                (0.27, 0.0),
                                (0.43, -0.05),
                                (0.50, 0.03),
                                (0.58, 0.0),
                                (0.73, -0.04),
                                (0.90, 0.0),
                            ],
                        );
                    }
                    Expression::Angry => {
                        pose.pitch +=
                            track(t, &[(0.0, 0.0), (0.22, 7.0), (0.65, 7.0), (1.18, 0.0)]);
                        pose.yaw += track(
                            t,
                            &[
                                (0.22, 0.0),
                                (0.27, 2.5),
                                (0.32, -2.5),
                                (0.37, 2.2),
                                (0.42, -2.2),
                                (0.47, 1.8),
                                (0.52, -1.4),
                                (0.57, 1.0),
                                (0.62, 0.0),
                            ],
                        );
                        pose.squash =
                            track(t, &[(0.75, 0.0), (0.88, 0.05), (1.02, -0.03), (1.18, 0.0)]);
                    }
                    Expression::Neutral => {}
                }
            }
        } else {
            demo.transition = None;
        }
    }
    if let Some((action, start)) = demo.action {
        let t = (now - start).max(0.0) as f32;
        let keys = action.keys();
        if !reduced && t < keys[keys.len() - 1].0 {
            moving = true;
            match action {
                Action::Nod => pose.pitch = (pose.pitch + track(t, keys)).clamp(-18.0, 14.0),
                Action::Shake => pose.yaw = (pose.yaw + track(t, keys)).clamp(-24.0, 24.0),
                Action::Blink => {}
            }
        } else {
            demo.action = None;
        }
    }
    if let Some(start) = demo.blink {
        let t = (now - start).max(0.0) as f32;
        if t < 0.26 {
            moving = true;
            pose.blink = track(t, Action::Blink.keys());
        } else {
            demo.blink = None;
        }
    }
    moving |= demo.hair.step(pose.yaw, 60.0, 0.45, dt, reduced);
    pose.lock_yaw = demo.hair.value;
    if moving {
        tx.wake_after(Duration::ZERO);
    }
    POSES.with(|poses| {
        let current = &mut poses.borrow_mut()[0];
        if *current == pose {
            return false;
        }
        *current = pose;
        demo.revision = demo.revision.wrapping_add(1);
        true
    })
}

fn view(demo: &Demo, cx: &mut rune::Cx<Demo>) -> rune::El {
    demo.reduced.set(cx.system_reduced_motion());
    let c = |hex| color::hex(hex).unwrap();
    let buttons = row().gap(10.0).children(
        [
            ("Neutral", Expression::Neutral),
            ("Happy", Expression::Happy),
            ("Angry", Expression::Angry),
        ]
        .map(|(label, value)| {
            let selected = demo.expression == value;
            el().key(label)
                .size(100.0, 40.0)
                .radius(10.0)
                .center()
                .focusable(true)
                .role("button")
                .label(label)
                .fill(c(if selected { "#F3AEC1" } else { "#312933" }))
                .hover_fill(c(if selected { "#FFC3D3" } else { "#473845" }))
                .child(
                    text(label)
                        .font(TextStyle::new(14.0, 600.0))
                        .color(c(if selected { "#241B25" } else { "#F7E6EE" })),
                )
                .on_press(move |demo: &mut Demo, tx: &mut rune::Tx| {
                    let pose = POSES.with(|poses| poses.borrow()[0]);
                    demo.expression = value;
                    demo.transition = Some((tx.clock(), [pose.lid, pose.bend, pose.cut]));
                    tx.wake_after(Duration::ZERO);
                })
        }),
    );
    let actions = row().gap(10.0).children(
        [
            ("Blink", Action::Blink),
            ("Nod", Action::Nod),
            ("Shake", Action::Shake),
        ]
        .map(|(label, action)| {
            el().key(label)
                .size(100.0, 40.0)
                .radius(10.0)
                .center()
                .focusable(true)
                .role("button")
                .label(label)
                .fill(c("#312933"))
                .hover_fill(c("#473845"))
                .child(
                    text(label)
                        .font(TextStyle::new(14.0, 600.0))
                        .color(c("#F7E6EE")),
                )
                .on_press(move |demo: &mut Demo, tx: &mut rune::Tx| {
                    if matches!(action, Action::Blink) {
                        if demo.blink.is_none() && demo.expression != Expression::Happy {
                            demo.blink = Some(tx.clock());
                        }
                    } else {
                        demo.action = Some((action, tx.clock()));
                    }
                    tx.wake_after(Duration::ZERO);
                })
        }),
    );
    col()
        .w_full()
        .h_full()
        .center()
        .gap(14.0)
        .fill(c("#211B24"))
        .child(
            text("hello from rune")
                .font(TextStyle::new(32.0, 700.0))
                .color(c("#FFF0F5")),
        )
        .child(
            el().size(348.0, 348.0)
                .radius(174.0)
                .center()
                .fill(c("#2D2330"))
                .child(
                    el().size(340.0, 340.0)
                        .label("Avatar")
                        .effect(MARK)
                        .effect_data([(demo.revision % 65536) as f32, 0.0, 0.0, 0.0])
                        .on_pointer_move_local(|demo: &mut Demo, point, tx| {
                            let x = point.x - point.w * 0.5;
                            let y = point.y - point.h * 0.5;
                            let distance = (x * x + y * y + (point.w * 0.6).powi(2)).sqrt();
                            demo.pointer = [40.0 * x / distance, 28.0 * y / distance];
                            tx.live_only();
                            tx.request_poll();
                        })
                        .on_hover_change(|demo: &mut Demo, inside, tx| {
                            if !inside {
                                demo.pointer = [0.0; 2];
                                tx.live_only();
                                tx.request_poll();
                            }
                        }),
                ),
        )
        .child(buttons)
        .child(actions)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::env::var_os("BOT_AVATAR_PACK").ok_or("Set BOT_AVATAR_PACK to a v1 pack file")?;
    let pack = std::fs::read(path)?;
    let poses = POSES.with(Clone::clone);
    poses.borrow_mut().push(AvatarPose::default());
    let compositor = AvatarCompositor::new(&[&pack], poses, &[(MARK, 0)])?;
    App::new(AppSpec {
        poll: Some(poll),
        ..AppSpec::new("Rune bot-avatar", (520.0, 570.0), Demo::default, view)
    })
    .compositor(compositor)
    .run();
    Ok(())
}
