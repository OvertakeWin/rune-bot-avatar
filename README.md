# rune-bot-avatar

Native GPU rendering of layered [bot-avatar](https://github.com/Jaciezyt/bot-avatar) packs in [Rune](https://github.com/anomalyco/rune) apps. Uses Rune's wgpu compositor; no webview or per-frame CPU pixel readback.

[recording_20261210_162542.webm](https://github.com/user-attachments/assets/afb721f0-dbaf-4f36-985a-7f779d8ad9bd)

## Try it

Run the native demo with [Nadeshiko](https://github.com/OvertakeWin/bot-avatar/blob/3f5149a836f51bbc7da816377abe06ce1c2ae97e/avatars/nadeshiko.json), the upstream demo character. Her art is for [non-commercial demonstration only](https://github.com/OvertakeWin/bot-avatar#license) and is downloaded separately. This repository does not bundle character art.

```sh
demo_dir=$(mktemp -d)
curl --fail --location \
  https://raw.githubusercontent.com/OvertakeWin/bot-avatar/3f5149a836f51bbc7da816377abe06ce1c2ae97e/avatars/nadeshiko.json \
  --output "$demo_dir/nadeshiko.json" &&
  BOT_AVATAR_PACK="$demo_dir/nadeshiko.json" cargo run --locked --example viewer
```

Move the pointer over the portrait to see the springy head and eye tracking. Use **Neutral**, **Happy**, and **Angry** to switch expressions, or **Blink**, **Nod**, and **Shake** to play short actions. To try your own avatar, point `BOT_AVATAR_PACK` at another trusted v1 pack you have permission to use.

## Integrate

1. Create an `AvatarControls` handle with one `AvatarPose` per pack.
2. Pass pack bytes, the handle, and `(effect_mark, pack_index)` pairs to `AvatarCompositor::new`. Register it with `App::compositor`.
3. Put `.effect(mark)` on a square Rune element. Use a unique nonzero mark for each visible slot, even if two slots show the same pack.
4. Update poses on the UI thread and invalidate the effect when a pose changes (for example, pass a changing revision in `.effect_data(...)`). Your app owns timing, pointer following, and reaction policy.

Use the same Rune git revision as this crate and apply the Rune `[patch.crates-io]` entries from this manifest in your app's workspace root. Cargo does not inherit patches from dependencies. This is a git dependency, not a crates.io release.

## Scope

The renderer supports the v1 `back`, `face`, `hair`, and `eyes` layers, with relief, head turns, eye tracking, blinking and eye expressions. It is intended for trusted authored packs; it is not a validator for arbitrary uploads. Optional `hairFloat` texture maps, the browser pack maker, and full upstream action playback are not included.

The relief mesh and shader logic are derived from Jaciezyt's MIT-licensed bot-avatar ([upstream revision](https://github.com/Jaciezyt/bot-avatar/tree/f92570f78072b287c0157dd61ea15fdd5e745e50)). See [LICENSE](LICENSE). The code license does not cover third-party character art.
