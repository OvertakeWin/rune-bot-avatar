use rune::{App, AppSpec, el};
use rune_bot_avatar::{AvatarCompositor, AvatarControls, AvatarPose};

const MARK: u32 = 1;
thread_local! {
    static POSES: AvatarControls = Default::default();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::env::var_os("BOT_AVATAR_PACK").ok_or("Set BOT_AVATAR_PACK to a v1 pack file")?;
    let pack = std::fs::read(path)?;
    let poses = POSES.with(Clone::clone);
    poses.borrow_mut().push(AvatarPose::default());
    let compositor = AvatarCompositor::new(&[&pack], poses, &[(MARK, 0)])?;
    App::new(AppSpec::new(
        "Rune bot-avatar",
        (440.0, 440.0),
        || (),
        |_, _| {
            let pose = POSES.with(|poses| poses.borrow()[0]);
            el().w_full().h_full().center().child(
                el().size(360.0, 360.0)
                    .label("Avatar")
                    .effect(MARK)
                    .effect_data([pose.yaw, pose.pitch, pose.bend, 0.0])
                    .on_pointer_move_local(|_: &mut (), point, _| {
                        POSES.with(|poses| {
                            let mut poses = poses.borrow_mut();
                            let pose = &mut poses[0];
                            pose.yaw = (point.x / point.w - 0.5) * 40.0;
                            pose.pitch = (point.y / point.h - 0.5) * 30.0;
                            pose.gaze_yaw = pose.yaw * 1.5;
                            pose.gaze_pitch = pose.pitch * 1.5;
                            pose.lock_yaw = pose.yaw;
                        });
                    })
                    .on_press(|_: &mut ()| {
                        POSES.with(|poses| {
                            let mut poses = poses.borrow_mut();
                            let pose = &mut poses[0];
                            pose.bend = 1.0 - pose.bend;
                            pose.lid = 1.0 - pose.bend;
                        });
                    }),
            )
        },
    ))
    .compositor(compositor)
    .run();
    Ok(())
}
