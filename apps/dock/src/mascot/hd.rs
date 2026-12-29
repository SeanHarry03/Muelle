//! High-definition PNG mascot packs for the Dock and menu bar.
//!
//! All Dock-side HD mascot logic lives here (embedded built-in pack, user pack
//! discovery, PNG decoding to premultiplied BGRA, aspect-matched virtual grid,
//! resampling cache, groove/workout helpers) so edits to existing mascot files
//! stay minimal and upstream-merge-friendly.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs,
    io::Cursor,
    path::Path,
};

use muelle_config::{
    DEFAULT_MASCOT_PACK, MascotPackGroove, MascotPackGrooveMode, MascotPackManifest,
    MascotPackPoses, MascotPackWorkout, MascotPackWorkoutMode, mascot_packs_dir,
    safe_pack_asset_path, sanitize_mascot_pack_id,
};
use muelle_shell::icons::IconImage;

use super::{
    Character,
    art::{Face, shrink},
    placement::Place,
};

/// Anchor width in virtual cells used to compute proportions for hops,
/// headroom, held mail, laptop and workout landmarks.
const VIRTUAL_COLUMNS: usize = 22;
/// Maximum PNG dimension accepted from user packs.
const MAX_PNG_SIDE: u32 = 2048;
/// Maximum decoded byte buffer size accepted from user packs (64 MiB).
const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;
/// Upper bound on cached resized pose frames per loaded pack.
const MAX_CACHE_ENTRIES: usize = 64;
/// Maximum postcard portrait dimensions in postcard cells so any aspect fits
/// cleanly inside both the front scene and the back stamp.
const POSTCARD_MAX_CELLS: (f32, f32) = (28.0, 30.0);

/// Built-in `"gemini"` HD mascot pack embedded in `muelle.exe`.
const EMBEDDED_GEMINI_MANIFEST: &str =
    include_str!("../../../../assets/mascots/hd/gemini/pack.json");
const EMBEDDED_GEMINI_FILES: &[(&str, &[u8])] = &[
    (
        "neutral.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/neutral.png"),
    ),
    (
        "neutral_step.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/neutral_step.png"),
    ),
    (
        "happy.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/happy.png"),
    ),
    (
        "happy_step.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/happy_step.png"),
    ),
    (
        "love.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/love.png"),
    ),
    (
        "sad.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/sad.png"),
    ),
    (
        "sleep.png",
        include_bytes!("../../../../assets/mascots/hd/gemini/sleep.png"),
    ),
];

struct PoseSet {
    neutral: IconImage,
    neutral_step: Option<IconImage>,
    happy: Option<IconImage>,
    happy_step: Option<IconImage>,
    love: Option<IconImage>,
    love_step: Option<IconImage>,
    sad: Option<IconImage>,
    sad_step: Option<IconImage>,
    sleep: Option<IconImage>,
    sleep_step: Option<IconImage>,
}

impl PoseSet {
    fn aspect(&self) -> f32 {
        self.neutral.width as f32 / self.neutral.height.max(1) as f32
    }

    /// Selects the source pose and whether a step bounce should be synthesized.
    fn pick(&self, face: Face, step: bool) -> (&IconImage, bool) {
        if step {
            match face {
                Face::Neutral => match &self.neutral_step {
                    Some(image) => (image, false),
                    None => (&self.neutral, true),
                },
                Face::Happy => (
                    self.happy_step
                        .as_ref()
                        .or(self.happy.as_ref())
                        .unwrap_or(&self.neutral),
                    false,
                ),
                Face::Love => (
                    self.love_step
                        .as_ref()
                        .or(self.love.as_ref())
                        .or(self.happy.as_ref())
                        .unwrap_or(&self.neutral),
                    false,
                ),
                Face::Sad => (
                    self.sad_step
                        .as_ref()
                        .or(self.sad.as_ref())
                        .unwrap_or(&self.neutral),
                    false,
                ),
                Face::Sleep => (
                    self.sleep_step
                        .as_ref()
                        .or(self.sleep.as_ref())
                        .unwrap_or(&self.neutral),
                    false,
                ),
            }
        } else {
            let image = match face {
                Face::Neutral => &self.neutral,
                Face::Happy => self.happy.as_ref().unwrap_or(&self.neutral),
                Face::Love => self
                    .love
                    .as_ref()
                    .or(self.happy.as_ref())
                    .unwrap_or(&self.neutral),
                Face::Sad => self.sad.as_ref().unwrap_or(&self.neutral),
                Face::Sleep => self.sleep.as_ref().unwrap_or(&self.neutral),
            };
            (image, false)
        }
    }
}

struct LoadedPack {
    manifest: MascotPackManifest,
    poses: PoseSet,
    bar_poses: Option<PoseSet>,
    groove_prop: Option<IconImage>,
    groove_glint: Option<IconImage>,
    cache: HashMap<(u8, bool, (u32, u32), bool), IconImage>,
}

fn face_key(face: Face) -> u8 {
    match face {
        Face::Neutral => 0,
        Face::Happy => 1,
        Face::Love => 2,
        Face::Sad => 3,
        Face::Sleep => 4,
    }
}

impl LoadedPack {
    fn pose_set(&self, on_bar: bool) -> &PoseSet {
        if on_bar && let Some(bar) = &self.bar_poses {
            return bar;
        }
        &self.poses
    }

    fn virtual_cells(&self) -> (usize, usize) {
        let h = self.poses.neutral.height as f32;
        let w = self.poses.neutral.width.max(1) as f32;
        let rows = (VIRTUAL_COLUMNS as f32 * h / w).round().clamp(16.0, 40.0) as usize;
        (VIRTUAL_COLUMNS, rows)
    }

    fn pose_image(
        &mut self,
        face: Face,
        step: bool,
        target: (u32, u32),
        on_bar: bool,
    ) -> IconImage {
        let target = (target.0.max(1), target.1.max(1));
        let key = (face_key(face), step, target, on_bar);
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }
        let (src, bounce) = self.pose_set(on_bar).pick(face, step);
        let mut image = resize(src, target);
        if bounce {
            image = shift_up(&image, bounce_pixels(image.height));
        }
        if self.cache.len() >= MAX_CACHE_ENTRIES {
            self.cache.clear();
        }
        self.cache.insert(key, image.clone());
        image
    }
}

#[derive(Default)]
struct HdState {
    requested: Option<String>,
    resolved: bool,
    pack: Option<LoadedPack>,
}

thread_local! {
    static STATE: RefCell<HdState> = RefCell::new(HdState::default());
}

/// Selects the HD mascot pack to use (`None` defaults to `DEFAULT_MASCOT_PACK`).
/// Actual PNG decoding is deferred lazily until an HD mascot is rendered so
/// non-pack characters incur zero startup cost.
pub fn set(pack_id: Option<&str>) {
    STATE.with_borrow_mut(|state| {
        state.requested = pack_id.map(ToOwned::to_owned);
        state.resolved = false;
        state.pack = None;
    });
}

fn ensure_loaded(state: &mut HdState) {
    if state.resolved {
        return;
    }
    state.resolved = true;
    let raw = state.requested.as_deref().unwrap_or(DEFAULT_MASCOT_PACK);
    let Some(id) = sanitize_mascot_pack_id(raw) else {
        state.pack = None;
        return;
    };
    let user_dir = mascot_packs_dir().join(&id);
    if user_dir.is_dir()
        && let Some(loaded) = load_from_dir(&user_dir, &id)
    {
        state.pack = Some(loaded);
        return;
    }
    if id == DEFAULT_MASCOT_PACK {
        state.pack = load_embedded_gemini();
    } else {
        state.pack = None;
    }
}

fn with_pack<T>(read: impl FnOnce(&LoadedPack) -> T) -> Option<T> {
    STATE.with_borrow_mut(|state| {
        ensure_loaded(state);
        state.pack.as_ref().map(read)
    })
}

fn with_pack_mut<T>(read: impl FnOnce(&mut LoadedPack) -> T) -> Option<T> {
    STATE.with_borrow_mut(|state| {
        ensure_loaded(state);
        state.pack.as_mut().map(read)
    })
}

/// `true` when `character` is `Character::Pack` and a valid HD pack is loaded.
pub(super) fn is_active(character: Character) -> bool {
    character == Character::Pack && with_pack(|_| ()).is_some()
}

/// Virtual `(columns, rows)` grid matching the active pack's aspect ratio.
pub(super) fn cells() -> Option<(usize, usize)> {
    with_pack(LoadedPack::virtual_cells)
}

/// Exact pixel dimensions of the HD mascot at `place` and monitor `scale`.
pub(super) fn geometry_size(place: Place, scale: f32) -> Option<(u32, u32)> {
    with_pack(|pack| match place {
        Place::Bar { top, bottom, .. } => {
            let bar_height = (bottom - top).max(0) as f32;
            let tall = (bar_height * pack.manifest.bar_height_ratio)
                .round()
                .max(12.0);
            let aspect = pack.pose_set(true).aspect();
            let wide = (tall * aspect).round().max(8.0);
            (wide as u32, tall as u32)
        }
        Place::Along { .. } | Place::Under { .. } => {
            let tall = (pack.manifest.dock_height * scale).round().max(32.0);
            let aspect = pack.poses.aspect();
            let wide = (tall * aspect).round().max(24.0);
            (wide as u32, tall as u32)
        }
    })
}

/// Renders `(face, step)` at `target` pixels, using `bar_poses` when `on_bar`.
pub(super) fn pose_image(
    face: Face,
    step: bool,
    target: (u32, u32),
    on_bar: bool,
) -> Option<IconImage> {
    with_pack_mut(|pack| pack.pose_image(face, step, target, on_bar))
}

/// Renders the workout pose corresponding to `face` at `target` pixels:
/// resting -> `Neutral`, lifting effort (`Sleep`) -> `Happy` step/cheer,
/// finish celebration (`Happy`) -> `Love` (falling back to `Happy` -> `Neutral`).
pub(super) fn workout_image(face: Face, target: (u32, u32)) -> Option<IconImage> {
    let (mapped_face, step) = match face {
        Face::Neutral => (Face::Neutral, false),
        Face::Sleep => (Face::Happy, true),
        Face::Happy => (Face::Love, false),
        other => (other, false),
    };
    pose_image(mapped_face, step, target, false)
}

/// `true` when workout uses HD sprite choreography without pixel vector arms.
pub(super) fn has_sprite_workout() -> bool {
    with_pack(|pack| pack.manifest.workout.mode == MascotPackWorkoutMode::Sprites).unwrap_or(true)
}

/// Virtual-cell workout landmarks when the active pack selects `Rig` mode.
#[allow(clippy::type_complexity)]
pub(super) fn workout_landmarks()
-> Option<(f32, [(f32, f32); 2], [f32; 2], f32, f32, f32, f32, f32)> {
    with_pack(|pack| {
        if pack.manifest.workout.mode != MascotPackWorkoutMode::Rig {
            return None;
        }
        let (cols, rows) = pack.virtual_cells();
        let (cols, rows) = (cols as f32, rows as f32);
        let w = &pack.manifest.workout;
        let shoulders = w.shoulders.unwrap_or([[0.27, 0.72], [0.73, 0.72]]);
        let grips = w.grips.unwrap_or([0.33, 0.67]);
        let low = w.low.unwrap_or(0.88).clamp(0.40, 0.96) * rows;
        let high = (w.high.unwrap_or(0.80).clamp(0.30, 0.94) * rows).min(low);
        let width = w.bar_width.unwrap_or(1.20).clamp(0.60, 1.80) * cols;
        let plate = w.plate_height.unwrap_or(0.14).clamp(0.06, 0.25) * rows;
        let arm = w.arm_thickness.unwrap_or(0.032).clamp(0.015, 0.08) * rows;
        Some((
            cols * 0.5,
            [
                (shoulders[0][0] * cols, shoulders[0][1] * rows),
                (shoulders[1][0] * cols, shoulders[1][1] * rows),
            ],
            [grips[0] * cols, grips[1] * cols],
            low,
            high,
            width,
            plate,
            arm,
        ))
    })
    .flatten()
}

/// Optional `#rrggbb` hand color for workout `Rig` mode.
pub(super) fn hand_color() -> Option<[u8; 3]> {
    with_pack(|pack| pack.manifest.hand_rgb()).flatten()
}

pub(super) fn groove_mode() -> MascotPackGrooveMode {
    with_pack(|pack| pack.manifest.groove.mode).unwrap_or(MascotPackGrooveMode::None)
}

pub(super) fn groove_face() -> Face {
    with_pack(|pack| {
        if pack
            .manifest
            .groove
            .face
            .as_deref()
            .is_some_and(|face| face.eq_ignore_ascii_case("sleep"))
        {
            Face::Sleep
        } else {
            Face::Happy
        }
    })
    .unwrap_or(Face::Happy)
}

pub(super) fn groove_sways() -> bool {
    with_pack(|pack| pack.manifest.groove.sways).unwrap_or(false)
}

/// Resized custom groove prop (and optional glint) for `MascotPackGrooveMode::Prop`.
/// Preserves the prop's own aspect ratio anchored to `target.0` width so props
/// taller than the character canvas sit naturally over its head.
pub(super) fn groove_images(target: (u32, u32)) -> Option<(IconImage, Option<IconImage>)> {
    with_pack(|pack| {
        let prop = pack.groove_prop.as_ref()?;
        let wide = target.0.max(1);
        let tall =
            ((wide as f32 * prop.height as f32 / prop.width.max(1) as f32).round() as u32).max(1);
        let size = (wide, tall);
        let base = resize(prop, size);
        let glint = pack.groove_glint.as_ref().map(|img| resize(img, size));
        Some((base, glint))
    })
    .flatten()
}

/// Aspect-fitted portrait cell box `(width_cells, height_cells)` for postcards.
pub(super) fn portrait_cells() -> Option<(f32, f32)> {
    with_pack(|pack| {
        let aspect = pack.poses.aspect();
        let (max_w, max_h) = POSTCARD_MAX_CELLS;
        if max_h * aspect <= max_w {
            ((max_h * aspect).round().max(1.0), max_h)
        } else {
            (max_w, (max_w / aspect).round().max(1.0))
        }
    })
}

/// Renders a crisp happy/neutral portrait at `target` pixels for postcards.
pub(super) fn portrait_image(target: (u32, u32)) -> Option<IconImage> {
    pose_image(Face::Happy, false, target, false)
}

/* ----------------------------------------------------------- Pack Loading */

fn load_embedded_gemini() -> Option<LoadedPack> {
    let manifest = serde_json::from_str::<MascotPackManifest>(EMBEDDED_GEMINI_MANIFEST)
        .ok()?
        .sanitized();
    let read = |rel: &str| -> Option<IconImage> {
        let (_, bytes) = EMBEDDED_GEMINI_FILES
            .iter()
            .find(|(name, _)| *name == rel)?;
        decode_png(bytes)
    };
    build_pack(manifest, read)
}

fn load_from_dir(dir: &Path, id: &str) -> Option<LoadedPack> {
    let manifest_path = dir.join("pack.json");
    let manifest = if manifest_path.is_file() {
        let bytes = fs::read(&manifest_path).ok()?;
        serde_json::from_slice::<MascotPackManifest>(&bytes)
            .ok()?
            .sanitized()
    } else if dir.join("neutral.png").is_file() {
        synthesize_manifest(dir, id).sanitized()
    } else {
        return None;
    };
    let read = |rel: &str| -> Option<IconImage> {
        let path = safe_pack_asset_path(dir, rel)?;
        let bytes = fs::read(path).ok()?;
        decode_png(&bytes)
    };
    build_pack(manifest, read)
}

fn synthesize_manifest(dir: &Path, id: &str) -> MascotPackManifest {
    let opt = |file: &str| dir.join(file).is_file().then(|| file.to_owned());
    MascotPackManifest {
        id: id.to_owned(),
        name: id.to_owned(),
        names: BTreeMap::new(),
        dock_height: 88.0,
        bar_height_ratio: 0.88,
        hand_color: None,
        backdrop: None,
        poses: MascotPackPoses {
            neutral: "neutral.png".to_owned(),
            neutral_step: opt("neutral_step.png"),
            happy: opt("happy.png"),
            happy_step: opt("happy_step.png"),
            love: opt("love.png"),
            love_step: opt("love_step.png"),
            sad: opt("sad.png"),
            sad_step: opt("sad_step.png"),
            sleep: opt("sleep.png"),
            sleep_step: opt("sleep_step.png"),
        },
        bar_poses: None,
        groove: MascotPackGroove::default(),
        workout: MascotPackWorkout::default(),
    }
}

fn load_pose_set(
    poses: &MascotPackPoses,
    read: &impl Fn(&str) -> Option<IconImage>,
) -> Option<PoseSet> {
    let neutral = read(&poses.neutral)?;
    let opt = |rel: &Option<String>| rel.as_deref().and_then(read);
    Some(PoseSet {
        neutral,
        neutral_step: opt(&poses.neutral_step),
        happy: opt(&poses.happy),
        happy_step: opt(&poses.happy_step),
        love: opt(&poses.love),
        love_step: opt(&poses.love_step),
        sad: opt(&poses.sad),
        sad_step: opt(&poses.sad_step),
        sleep: opt(&poses.sleep),
        sleep_step: opt(&poses.sleep_step),
    })
}

fn build_pack(
    manifest: MascotPackManifest,
    read: impl Fn(&str) -> Option<IconImage>,
) -> Option<LoadedPack> {
    let poses = load_pose_set(&manifest.poses, &read)?;
    let bar_poses = manifest
        .bar_poses
        .as_ref()
        .and_then(|bar| load_pose_set(bar, &read));
    let (groove_prop, groove_glint) = if manifest.groove.mode == MascotPackGrooveMode::Prop {
        (
            manifest.groove.prop.as_deref().and_then(&read),
            manifest.groove.glint.as_deref().and_then(&read),
        )
    } else {
        (None, None)
    };
    Some(LoadedPack {
        manifest,
        poses,
        bar_poses,
        groove_prop,
        groove_glint,
        cache: HashMap::new(),
    })
}

/* ----------------------------------------------------------- PNG & Pixels */

/// Decodes any valid PNG (RGBA8, RGB8, Gray, GrayAlpha, Indexed, 16-bit) into
/// a premultiplied-alpha BGRA `IconImage` for DirectComposition.
fn decode_png(bytes: &[u8]) -> Option<IconImage> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_PNG_BYTES,
        },
    );
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let output = reader.next_frame(&mut buf).ok()?;
    if output.width == 0
        || output.height == 0
        || output.width > MAX_PNG_SIDE
        || output.height > MAX_PNG_SIDE
        || output.bit_depth != png::BitDepth::Eight
    {
        return None;
    }
    let data = &buf[..output.buffer_size()];
    let pixels = (output.width as usize).checked_mul(output.height as usize)?;
    let mut bgra = Vec::with_capacity(pixels.checked_mul(4)?);
    let premul = |channel: u8, alpha: u8| -> u8 {
        ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
    };
    match output.color_type {
        png::ColorType::Rgba => {
            for pixel in data.as_chunks::<4>().0 {
                let a = pixel[3];
                bgra.extend_from_slice(&[
                    premul(pixel[2], a),
                    premul(pixel[1], a),
                    premul(pixel[0], a),
                    a,
                ]);
            }
        }
        png::ColorType::Rgb => {
            for pixel in data.as_chunks::<3>().0 {
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for pixel in data.as_chunks::<2>().0 {
                let a = pixel[1];
                let g = premul(pixel[0], a);
                bgra.extend_from_slice(&[g, g, g, a]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in data {
                bgra.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => return None,
    }
    if bgra.len() != pixels * 4 {
        return None;
    }
    Some(IconImage {
        width: output.width,
        height: output.height,
        bgra,
    })
}

fn resize(src: &IconImage, target: (u32, u32)) -> IconImage {
    let target = (target.0.max(1), target.1.max(1));
    if (src.width, src.height) == target {
        return src.clone();
    }
    shrink(src, target.0, target.1)
}

fn bounce_pixels(height: u32) -> u32 {
    if height >= 24 {
        2
    } else if height > 2 {
        1
    } else {
        0
    }
}

/// Synthesizes a light step frame by shifting pixels up by `shift` rows.
fn shift_up(image: &IconImage, shift: u32) -> IconImage {
    if shift == 0 || shift >= image.height {
        return image.clone();
    }
    let row_bytes = image.width as usize * 4;
    let mut bgra = vec![0u8; image.bgra.len()];
    let copy_rows = (image.height - shift) as usize;
    let src_start = shift as usize * row_bytes;
    let copy_len = copy_rows * row_bytes;
    bgra[..copy_len].copy_from_slice(&image.bgra[src_start..src_start + copy_len]);
    IconImage {
        width: image.width,
        height: image.height,
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Context, Result};
    use muelle_core::frame::DockEdge;

    use super::*;
    use crate::mascot::{groove, placement::Geometry, workout};

    fn encode_png(
        width: u32,
        height: u32,
        color_type: png::ColorType,
        bit_depth: png::BitDepth,
        data: &[u8],
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color_type);
        encoder.set_depth(bit_depth);
        encoder.write_header()?.write_image_data(data)?;
        Ok(out)
    }

    #[test]
    fn embedded_gemini_pack_loads_and_renders_every_pose() -> Result<()> {
        set(None);
        assert!(is_active(Character::Pack));
        assert!(!is_active(Character::Santa));

        let (cols, rows) = cells().context("cells")?;
        assert_eq!(cols, VIRTUAL_COLUMNS);
        assert_eq!(rows, 34);

        let dock_place = Place::Along {
            left: 0,
            right: 800,
            top: 900,
            edge: DockEdge::Bottom,
        };
        let geom = Geometry::new(Character::Pack, dock_place, 1.0);
        assert_eq!(geom.sprite, Some((60, 92)));
        assert_eq!(geom.crab, (60.0, 92.0));

        let bar_place = Place::Bar {
            left: 0,
            right: 400,
            top: 0,
            bottom: 28,
        };
        let bar_geom = Geometry::new(Character::Pack, bar_place, 1.0);
        assert_eq!(bar_geom.sprite, Some((16, 25)));

        for face in Face::ALL {
            for step in [false, true] {
                let image = pose_image(face, step, (60, 92), false).context("pose")?;
                assert_eq!((image.width, image.height), (60, 92));
                assert!(image.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
                // Premultiplied alpha invariant: every RGB channel <= alpha.
                assert!(
                    image
                        .bgra
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
                );
            }
            let workout = workout_image(face, (60, 92)).context("workout")?;
            assert_eq!((workout.width, workout.height), (60, 92));
        }

        assert!(has_sprite_workout());
        assert_eq!(groove_mode(), MascotPackGrooveMode::None);
        assert_eq!(groove::face(Character::Pack), Face::Happy);
        assert_eq!(hand_color(), Some([0xff, 0xe4, 0xd2]));

        let rig = workout::Rig::new(Character::Pack, (60.0, 92.0), 400.0);
        assert_eq!(rig.insets(), (0.0, 0.0));

        let portrait = portrait_image((60, 90)).context("portrait")?;
        assert_eq!((portrait.width, portrait.height), (60, 90));
        let (pw, ph) = portrait_cells().context("portrait cells")?;
        assert!(pw <= POSTCARD_MAX_CELLS.0 && ph <= POSTCARD_MAX_CELLS.1);
        Ok(())
    }

    #[test]
    fn unknown_pack_clears_and_falls_back_to_santa() {
        set(Some("nonexistent_pack_xyz"));
        assert!(!is_active(Character::Pack));
        assert_eq!(
            crate::mascot::art::cells(Character::Pack),
            crate::mascot::art::cells(Character::Santa)
        );
        // Reset back to default embedded pack.
        set(None);
        assert!(is_active(Character::Pack));
    }

    #[test]
    fn decode_png_handles_rgba_rgb_gray_and_16bit_with_premultiplied_bgra() -> Result<()> {
        // RGBA8 with semi-transparent red pixel (255, 0, 128, 128).
        let rgba = encode_png(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[255, 0, 128, 128],
        )?;
        let img = decode_png(&rgba).context("rgba")?;
        assert_eq!(img.bgra, [64, 0, 128, 128]);

        // RGB8 opaque.
        let rgb = encode_png(
            1,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            &[10, 20, 30],
        )?;
        let img = decode_png(&rgb).context("rgb")?;
        assert_eq!(img.bgra, [30, 20, 10, 255]);

        // Grayscale8.
        let gray = encode_png(
            1,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            &[200],
        )?;
        let img = decode_png(&gray).context("gray")?;
        assert_eq!(img.bgra, [200, 200, 200, 255]);

        // 16-bit RGBA (big-endian per channel).
        let rgba16 = encode_png(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Sixteen,
            &[0xff, 0xff, 0x00, 0x00, 0x80, 0x80, 0xff, 0xff],
        )?;
        let img = decode_png(&rgba16).context("rgba16")?;
        assert_eq!(img.bgra, [0x80, 0x00, 0xff, 0xff]);

        // Indexed/palette PNG with tRNS transparency.
        let mut indexed = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut indexed, 2, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![255, 0, 0, 0, 255, 0]);
            encoder.set_trns(vec![128, 255]);
            encoder.write_header()?.write_image_data(&[0, 1])?;
        }
        let img = decode_png(&indexed).context("indexed")?;
        assert_eq!(img.bgra, [0, 0, 128, 128, 0, 255, 0, 255]);
        Ok(())
    }

    #[test]
    fn user_pack_manifest_supports_bar_poses_custom_groove_rig_and_rejects_traversal() -> Result<()>
    {
        let dir =
            std::env::temp_dir().join(format!("muelle-hd-pack-full-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;

        let tall = encode_png(
            4,
            8,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[200, 100, 50, 255].repeat(32),
        )?;
        let wide = encode_png(
            8,
            4,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[50, 200, 100, 255].repeat(32),
        )?;
        let prop = encode_png(
            4,
            10,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[255, 255, 0, 255].repeat(40),
        )?;
        fs::write(dir.join("neutral.png"), &tall)?;
        fs::write(dir.join("bar.png"), &wide)?;
        fs::write(dir.join("prop.png"), &prop)?;
        fs::write(dir.join("glint.png"), &prop)?;

        let manifest = r##"{
            "id": "custom",
            "name": "Custom",
            "handColor": "#112233",
            "poses": { "neutral": "neutral.png" },
            "barPoses": { "neutral": "bar.png" },
            "groove": { "mode": "prop", "prop": "prop.png", "glint": "glint.png", "face": "sleep", "sways": true },
            "workout": { "mode": "rig", "low": 0.85, "high": 0.75 }
        }"##;
        fs::write(dir.join("pack.json"), manifest)?;

        let mut pack = load_from_dir(&dir, "custom").context("load custom")?;
        assert!(pack.bar_poses.is_some());
        assert_eq!(pack.manifest.groove.mode, MascotPackGrooveMode::Prop);
        assert!(pack.groove_prop.is_some() && pack.groove_glint.is_some());
        assert_eq!(pack.manifest.workout.mode, MascotPackWorkoutMode::Rig);
        assert_eq!(pack.manifest.hand_rgb(), Some([0x11, 0x22, 0x33]));

        let dock_px = pack.pose_image(Face::Neutral, false, (4, 8), false);
        let bar_px = pack.pose_image(Face::Neutral, false, (8, 4), true);
        // Dock neutral is RGB(200,100,50) -> BGRA(50,100,200,255); bar is BGRA(100,200,50,255).
        assert_eq!(&dock_px.bgra[..4], &[50, 100, 200, 255]);
        assert_eq!(&bar_px.bgra[..4], &[100, 200, 50, 255]);

        // Traversal attempt in pack.json must fail to load.
        let evil = r#"{"id":"evil","name":"Evil","poses":{"neutral":"../neutral.png"}}"#;
        fs::write(dir.join("pack.json"), evil)?;
        assert!(load_from_dir(&dir, "evil").is_none());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn user_pack_without_manifest_synthesizes_defaults_and_step_bounce() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("muelle-hd-pack-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;

        // 4x24 transparent PNG with an opaque pixel at bottom row y=23.
        let mut pixels = vec![0u8; 4 * 24 * 4];
        let bottom = 23 * 4 * 4;
        pixels[bottom..bottom + 4].copy_from_slice(&[255, 100, 50, 255]);
        let png = encode_png(4, 24, png::ColorType::Rgba, png::BitDepth::Eight, &pixels)?;
        fs::write(dir.join("neutral.png"), png)?;

        let mut pack = load_from_dir(&dir, "demo").context("load synthesized")?;
        assert_eq!(pack.manifest.id, "demo");
        assert!(pack.poses.neutral_step.is_none());

        let still = pack.pose_image(Face::Neutral, false, (4, 24), false);
        let step = pack.pose_image(Face::Neutral, true, (4, 24), false);
        // Bottom row pixel moved up by 2 rows (y=23 -> y=21).
        assert_eq!(still.bgra[23 * 4 * 4 + 3], 255);
        assert_eq!(step.bgra[23 * 4 * 4 + 3], 0);
        assert_eq!(step.bgra[21 * 4 * 4 + 3], 255);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
