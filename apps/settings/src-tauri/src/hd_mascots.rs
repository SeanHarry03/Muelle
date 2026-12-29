//! High-definition PNG mascot sprite-pack discovery, preview generation, and import.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fs,
    io::Cursor,
    path::Path,
    sync::OnceLock,
};

use base64::Engine as _;
use muelle_config::{
    DEFAULT_MASCOT_PACK, MascotPackGroove, MascotPackGrooveMode, MascotPackManifest,
    MascotPackPoses, MascotPackWorkout, MascotPackWorkoutMode, mascot_packs_dir,
    safe_pack_asset_path, sanitize_mascot_pack_id,
};
use serde::Serialize;

const MAX_PREVIEW_HEIGHT: u32 = 220;
const MAX_PREVIEW_WIDTH: u32 = 260;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;

const BUILTIN_GEMINI_MANIFEST: &str =
    include_str!("../../../../assets/mascots/hd/gemini/pack.json");
const BUILTIN_GEMINI_NEUTRAL: &[u8] =
    include_bytes!("../../../../assets/mascots/hd/gemini/neutral.png");
const BUILTIN_GEMINI_NEUTRAL_STEP: &[u8] =
    include_bytes!("../../../../assets/mascots/hd/gemini/neutral_step.png");
const BUILTIN_GEMINI_HAPPY: &[u8] =
    include_bytes!("../../../../assets/mascots/hd/gemini/happy.png");
const BUILTIN_GEMINI_HAPPY_STEP: &[u8] =
    include_bytes!("../../../../assets/mascots/hd/gemini/happy_step.png");
const BUILTIN_GEMINI_LOVE: &[u8] = include_bytes!("../../../../assets/mascots/hd/gemini/love.png");
const BUILTIN_GEMINI_SAD: &[u8] = include_bytes!("../../../../assets/mascots/hd/gemini/sad.png");
const BUILTIN_GEMINI_SLEEP: &[u8] =
    include_bytes!("../../../../assets/mascots/hd/gemini/sleep.png");

/// Preview metadata and inline frames sent to the Settings UI for each HD mascot pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HdMascotInfo {
    pub id: String,
    pub name: String,
    pub names: BTreeMap<String, String>,
    pub builtin: bool,
    pub backdrop: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Base64 PNG data URIs in order: `[neutral, sleep, happy, step, wave, love]`.
    pub frames: Vec<String>,
}

struct DecodedRgba {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Lists the built-in HD mascot pack first, followed by valid user-installed packs sorted by id.
#[tauri::command]
pub fn list_hd_mascots() -> Vec<HdMascotInfo> {
    list_packs_in(&mascot_packs_dir())
}

/// Prompts the user for a folder containing an HD PNG mascot pack, validates and installs it.
#[tauri::command]
pub async fn import_hd_mascot(
    window: tauri::WebviewWindow,
) -> Result<Option<HdMascotInfo>, String> {
    let owner = window
        .hwnd()
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = muelle_shell::folder::pick(owner, None) else {
            return Ok(None);
        };
        import_pack_from_dir(Path::new(&picked), &mascot_packs_dir()).map(Some)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Deletes a user-installed HD mascot pack by id; refuses to remove the built-in pack.
#[tauri::command]
pub fn remove_hd_mascot(id: String) -> Result<(), String> {
    remove_pack_from(&mascot_packs_dir(), &id)
}

fn builtin_asset(relative: &str) -> Option<&'static [u8]> {
    match relative {
        "neutral.png" => Some(BUILTIN_GEMINI_NEUTRAL),
        "neutral_step.png" => Some(BUILTIN_GEMINI_NEUTRAL_STEP),
        "happy.png" => Some(BUILTIN_GEMINI_HAPPY),
        "happy_step.png" => Some(BUILTIN_GEMINI_HAPPY_STEP),
        "love.png" => Some(BUILTIN_GEMINI_LOVE),
        "sad.png" => Some(BUILTIN_GEMINI_SAD),
        "sleep.png" => Some(BUILTIN_GEMINI_SLEEP),
        _ => None,
    }
}

fn builtin_gemini() -> Option<HdMascotInfo> {
    static CACHE: OnceLock<Option<HdMascotInfo>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let manifest = serde_json::from_str::<MascotPackManifest>(BUILTIN_GEMINI_MANIFEST)
                .ok()?
                .sanitized();
            build_info(&manifest, DEFAULT_MASCOT_PACK.to_owned(), true, |rel| {
                builtin_asset(rel).map(Cow::Borrowed)
            })
        })
        .clone()
}

fn list_packs_in(packs_root: &Path) -> Vec<HdMascotInfo> {
    let mut packs = Vec::new();
    if let Some(gemini) = builtin_gemini() {
        packs.push(gemini);
    }
    let Ok(entries) = fs::read_dir(packs_root) else {
        return packs;
    };
    let mut user_packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(folder_name) = file_name.to_str() else {
            continue;
        };
        let Some(clean_id) = sanitize_mascot_pack_id(folder_name) else {
            continue;
        };
        if clean_id == DEFAULT_MASCOT_PACK {
            continue;
        }
        if let Some(info) = load_pack_from_dir(&path, &clean_id) {
            user_packs.push(info);
        }
    }
    user_packs.sort_by(|a, b| a.id.cmp(&b.id));
    packs.extend(user_packs);
    packs
}

fn load_pack_from_dir(pack_dir: &Path, pack_id: &str) -> Option<HdMascotInfo> {
    let manifest_path = pack_dir.join("pack.json");
    let meta = fs::metadata(&manifest_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let raw = fs::read_to_string(&manifest_path).ok()?;
    let manifest = serde_json::from_str::<MascotPackManifest>(&raw)
        .ok()?
        .sanitized();
    build_info(&manifest, pack_id.to_owned(), false, |rel| {
        read_pack_asset_bytes(pack_dir, rel).map(Cow::Owned)
    })
}

fn read_pack_asset_bytes(pack_dir: &Path, relative: &str) -> Option<Vec<u8>> {
    let path = safe_pack_asset_path(pack_dir, relative)?;
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ASSET_BYTES {
        return None;
    }
    fs::read(&path).ok()
}

fn build_info<'a>(
    manifest: &'a MascotPackManifest,
    id: String,
    builtin: bool,
    mut read_asset: impl FnMut(&str) -> Option<Cow<'a, [u8]>>,
) -> Option<HdMascotInfo> {
    let poses = &manifest.poses;
    let neutral_rel = poses.neutral.as_str();
    let neutral_bytes = read_asset(neutral_rel)?;
    let (neutral_uri, width, height) = frame_data_uri(&neutral_bytes)?;

    let mut cache: BTreeMap<&'a str, String> = BTreeMap::new();
    cache.insert(neutral_rel, neutral_uri.clone());

    let mut resolve = |candidates: &[Option<&'a str>]| -> String {
        for &rel in candidates.iter().flatten() {
            match cache.entry(rel) {
                Entry::Occupied(entry) => return entry.get().clone(),
                Entry::Vacant(entry) => {
                    if let Some(bytes) = read_asset(rel)
                        && let Some((uri, _, _)) = frame_data_uri(&bytes)
                    {
                        return entry.insert(uri).clone();
                    }
                }
            }
        }
        neutral_uri.clone()
    };

    let frames = vec![
        neutral_uri.clone(),
        resolve(&[poses.sleep.as_deref()]),
        resolve(&[poses.happy.as_deref()]),
        resolve(&[poses.neutral_step.as_deref()]),
        resolve(&[poses.happy_step.as_deref(), poses.happy.as_deref()]),
        resolve(&[poses.love.as_deref(), poses.happy.as_deref()]),
    ];

    let display_name = if manifest.name.trim().is_empty() {
        id.clone()
    } else {
        manifest.name.trim().to_owned()
    };

    Some(HdMascotInfo {
        id,
        name: display_name,
        names: manifest.names.clone(),
        builtin,
        backdrop: safe_backdrop(manifest.backdrop.as_deref()),
        width,
        height,
        frames,
    })
}

fn import_pack_from_dir(source_dir: &Path, packs_root: &Path) -> Result<HdMascotInfo, String> {
    if !source_dir.is_dir() {
        return Err("Selected path is not a folder".to_owned());
    }

    let manifest_path = source_dir.join("pack.json");
    let manifest = if manifest_path.is_file() {
        load_manifest_for_import(&manifest_path)?
    } else {
        autogenerate_manifest(source_dir)?
    };

    let unique_assets = collect_manifest_assets(&manifest);
    let mut validated_assets: Vec<(String, Vec<u8>)> = Vec::with_capacity(unique_assets.len());
    for rel in unique_assets {
        let src_path = safe_pack_asset_path(source_dir, &rel)
            .ok_or_else(|| format!("Invalid asset path in pack.json: {rel}"))?;
        let meta =
            fs::metadata(&src_path).map_err(|_| format!("Missing required PNG asset: {rel}"))?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ASSET_BYTES {
            return Err(format!("Unsupported PNG file size: {rel}"));
        }
        let bytes = fs::read(&src_path).map_err(|error| format!("Cannot read {rel}: {error}"))?;
        if decode_png_rgba(&bytes).is_none() {
            return Err(format!("Invalid PNG image: {rel}"));
        }
        validated_assets.push((rel, bytes));
    }

    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|error| format!("Failed to serialize pack.json: {error}"))?;

    fs::create_dir_all(packs_root)
        .map_err(|error| format!("Cannot create mascot-packs directory: {error}"))?;
    let dest_dir = packs_root.join(&manifest.id);
    if dest_dir.exists() {
        fs::remove_dir_all(&dest_dir)
            .map_err(|error| format!("Cannot replace existing mascot pack: {error}"))?;
    }
    fs::create_dir_all(&dest_dir)
        .map_err(|error| format!("Cannot create mascot pack folder: {error}"))?;

    for (rel, bytes) in &validated_assets {
        let target = safe_pack_asset_path(&dest_dir, rel)
            .ok_or_else(|| format!("Invalid destination asset path: {rel}"))?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Cannot create asset subfolder: {error}"))?;
        }
        fs::write(&target, bytes)
            .map_err(|error| format!("Failed to write asset {rel}: {error}"))?;
    }
    fs::write(dest_dir.join("pack.json"), manifest_json)
        .map_err(|error| format!("Failed to write pack.json: {error}"))?;

    load_pack_from_dir(&dest_dir, &manifest.id)
        .ok_or_else(|| "Imported mascot pack could not be loaded".to_owned())
}

fn load_manifest_for_import(manifest_path: &Path) -> Result<MascotPackManifest, String> {
    let meta =
        fs::metadata(manifest_path).map_err(|error| format!("Cannot read pack.json: {error}"))?;
    if meta.len() == 0 || meta.len() > MAX_MANIFEST_BYTES {
        return Err("pack.json is empty or too large".to_owned());
    }
    let raw = fs::read_to_string(manifest_path)
        .map_err(|error| format!("Cannot read pack.json: {error}"))?;
    let mut manifest = serde_json::from_str::<MascotPackManifest>(&raw)
        .map_err(|error| format!("Invalid pack.json: {error}"))?
        .sanitized();
    let clean_id = sanitize_mascot_pack_id(&manifest.id)
        .ok_or_else(|| "Invalid mascot pack id in pack.json".to_owned())?;
    if clean_id == DEFAULT_MASCOT_PACK {
        return Err("Pack id 'gemini' is reserved for the built-in mascot".to_owned());
    }
    manifest.id = clean_id;
    if manifest.name.trim().is_empty() {
        manifest.name = manifest.id.clone();
    }
    manifest.backdrop = safe_backdrop(manifest.backdrop.as_deref());
    Ok(manifest)
}

fn autogenerate_manifest(source_dir: &Path) -> Result<MascotPackManifest, String> {
    let entries =
        fs::read_dir(source_dir).map_err(|error| format!("Cannot read folder: {error}"))?;
    let mut png_files: Vec<(String, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("png") {
            continue;
        }
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(stem) = path
            .file_stem()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        png_files.push((stem, file_name));
    }
    png_files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if png_files.is_empty() {
        return Err("No PNG files found in the selected folder".to_owned());
    }

    let find_pose = |aliases: &[&str]| -> Option<String> {
        for &alias in aliases {
            if let Some((_, name)) = png_files.iter().find(|(stem, _)| stem == alias) {
                return Some(name.clone());
            }
        }
        None
    };

    let neutral = find_pose(&["neutral", "idle", "stand", "default", "normal"])
        .or_else(|| png_files.first().map(|(_, name)| name.clone()))
        .ok_or_else(|| "No PNG files found in the selected folder".to_owned())?;

    let pick_optional = |aliases: &[&str]| -> Option<String> {
        find_pose(aliases).filter(|name| name.as_str() != neutral.as_str())
    };

    let folder_label = source_dir
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Custom Pack");

    let id = slugify_pack_id(folder_label);
    let neutral_step = pick_optional(&[
        "neutral_step",
        "neutral-step",
        "walk",
        "step",
        "idle_step",
        "idle-step",
    ]);
    let happy = pick_optional(&["happy", "smile", "cheer", "joy"]);
    let happy_step = pick_optional(&["happy_step", "happy-step", "wave", "greet", "jump"]);
    let love = pick_optional(&["love", "heart", "blush"]);
    let love_step = pick_optional(&["love_step", "love-step"]);
    let sad = pick_optional(&["sad", "cry", "tired"]);
    let sad_step = pick_optional(&["sad_step", "sad-step"]);
    let sleep = pick_optional(&["sleep", "blink", "nap", "zzz"]);
    let sleep_step = pick_optional(&["sleep_step", "sleep-step"]);
    let poses = MascotPackPoses {
        neutral,
        neutral_step,
        happy,
        happy_step,
        love,
        love_step,
        sad,
        sad_step,
        sleep,
        sleep_step,
    };

    Ok(MascotPackManifest {
        id,
        name: folder_label.to_owned(),
        names: BTreeMap::new(),
        dock_height: 92.0,
        bar_height_ratio: 0.9,
        hand_color: None,
        backdrop: None,
        poses,
        bar_poses: None,
        groove: MascotPackGroove {
            mode: MascotPackGrooveMode::None,
            prop: None,
            glint: None,
            face: Some("happy".to_owned()),
            sways: false,
        },
        workout: MascotPackWorkout {
            mode: MascotPackWorkoutMode::Sprites,
            ..MascotPackWorkout::default()
        },
    }
    .sanitized())
}

fn collect_manifest_assets(manifest: &MascotPackManifest) -> BTreeSet<String> {
    let mut assets = BTreeSet::new();
    let mut insert_poses = |poses: &MascotPackPoses| {
        assets.insert(poses.neutral.clone());
        for rel in [
            &poses.neutral_step,
            &poses.happy,
            &poses.happy_step,
            &poses.love,
            &poses.love_step,
            &poses.sad,
            &poses.sad_step,
            &poses.sleep,
            &poses.sleep_step,
        ]
        .into_iter()
        .flatten()
        {
            assets.insert(rel.clone());
        }
    };
    insert_poses(&manifest.poses);
    if let Some(bar_poses) = &manifest.bar_poses {
        insert_poses(bar_poses);
    }
    if let Some(prop) = &manifest.groove.prop {
        assets.insert(prop.clone());
    }
    if let Some(glint) = &manifest.groove.glint {
        assets.insert(glint.clone());
    }
    assets
}

fn remove_pack_from(packs_root: &Path, raw_id: &str) -> Result<(), String> {
    let clean_id =
        sanitize_mascot_pack_id(raw_id).ok_or_else(|| "Invalid mascot pack id".to_owned())?;
    if clean_id == DEFAULT_MASCOT_PACK {
        return Err("Cannot remove built-in mascot pack".to_owned());
    }
    let target = packs_root.join(&clean_id);
    if target.exists() {
        fs::remove_dir_all(&target)
            .map_err(|error| format!("Failed to remove mascot pack: {error}"))?;
    }
    Ok(())
}

fn slugify_pack_id(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '_' {
            slug.push('_');
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let trimmed = slug.trim_matches(['-', '_']);
    let candidate = if trimmed.is_empty() {
        let mut hash: u32 = 0x811c_9dc5;
        for byte in raw.as_bytes() {
            hash ^= u32::from(*byte);
            hash = hash.wrapping_mul(0x0100_0193);
        }
        format!("pack-{hash:08x}")
    } else if trimmed == DEFAULT_MASCOT_PACK {
        format!("{trimmed}-custom")
    } else {
        trimmed.to_owned()
    };
    sanitize_mascot_pack_id(&candidate).unwrap_or_else(|| "custom-pack".to_owned())
}

fn safe_backdrop(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return None;
    }
    if trimmed.contains([';', '{', '}', '\r', '\n']) {
        return None;
    }
    if trimmed.to_ascii_lowercase().contains("url(") {
        return None;
    }
    Some(trimmed.to_owned())
}

fn frame_data_uri(bytes: &[u8]) -> Option<(String, u32, u32)> {
    let decoded = decode_png_rgba(bytes)?;
    let (dst_w, dst_h) = preview_dimensions(decoded.width, decoded.height);
    if dst_w == decoded.width && dst_h == decoded.height {
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        return Some((
            format!("data:image/png;base64,{encoded}"),
            decoded.width,
            decoded.height,
        ));
    }
    let scaled = downscale_rgba(&decoded, dst_w, dst_h)?;
    let png_bytes = encode_png_rgba(dst_w, dst_h, &scaled)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some((format!("data:image/png;base64,{encoded}"), dst_w, dst_h))
}

fn preview_dimensions(width: u32, height: u32) -> (u32, u32) {
    if width <= MAX_PREVIEW_WIDTH && height <= MAX_PREVIEW_HEIGHT {
        return (width, height);
    }
    let scale_w = f64::from(MAX_PREVIEW_WIDTH) / f64::from(width);
    let scale_h = f64::from(MAX_PREVIEW_HEIGHT) / f64::from(height);
    let scale = scale_w.min(scale_h);
    let dst_w = (f64::from(width) * scale).round().max(1.0) as u32;
    let dst_h = (f64::from(height) * scale).round().max(1.0) as u32;
    (dst_w.min(MAX_PREVIEW_WIDTH), dst_h.min(MAX_PREVIEW_HEIGHT))
}

fn decode_png_rgba(bytes: &[u8]) -> Option<DecodedRgba> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    if buf_size == 0 || buf_size > MAX_DECODED_BYTES {
        return None;
    }
    let mut raw = vec![0u8; buf_size];
    let info = reader.next_frame(&mut raw).ok()?;
    if info.width == 0 || info.height == 0 || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let frame = raw.get(..info.buffer_size())?;
    let pixel_count = usize::try_from(info.width)
        .ok()?
        .checked_mul(usize::try_from(info.height).ok()?)?;
    let rgba_len = pixel_count.checked_mul(4)?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => frame.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(rgba_len);
            for &[r, g, b] in frame.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(rgba_len);
            for &[gray, alpha] in frame.as_chunks::<2>().0 {
                out.extend_from_slice(&[gray, gray, gray, alpha]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(rgba_len);
            for &gray in frame {
                out.extend_from_slice(&[gray, gray, gray, 255]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };
    if rgba.len() != rgba_len {
        return None;
    }
    Some(DecodedRgba {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Area-box downscaling in premultiplied alpha space to preserve clean anti-aliased edges.
fn downscale_rgba(src: &DecodedRgba, dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    let dst_len = usize::try_from(dst_w)
        .ok()?
        .checked_mul(usize::try_from(dst_h).ok()?)?
        .checked_mul(4)?;
    let mut out = vec![0u8; dst_len];
    let x_scale = f64::from(src.width) / f64::from(dst_w);
    let y_scale = f64::from(src.height) / f64::from(dst_h);
    let src_stride = usize::try_from(src.width).ok()?;
    let dst_stride = usize::try_from(dst_w).ok()?;

    for dy in 0..dst_h {
        let y0 = f64::from(dy) * y_scale;
        let y1 = f64::from(dy + 1) * y_scale;
        let sy_start = (y0.floor().max(0.0) as u32).min(src.height);
        let sy_end = (y1.ceil().max(0.0) as u32).min(src.height);

        for dx in 0..dst_w {
            let x0 = f64::from(dx) * x_scale;
            let x1 = f64::from(dx + 1) * x_scale;
            let sx_start = (x0.floor().max(0.0) as u32).min(src.width);
            let sx_end = (x1.ceil().max(0.0) as u32).min(src.width);

            let mut sum_r = 0.0;
            let mut sum_g = 0.0;
            let mut sum_b = 0.0;
            let mut sum_a = 0.0;
            let mut sum_w = 0.0;

            for sy in sy_start..sy_end {
                let wy = (y1.min(f64::from(sy + 1)) - y0.max(f64::from(sy))).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                let row_offset = sy as usize * src_stride;
                for sx in sx_start..sx_end {
                    let wx = (x1.min(f64::from(sx + 1)) - x0.max(f64::from(sx))).max(0.0);
                    let w = wx * wy;
                    if w <= 0.0 {
                        continue;
                    }
                    let idx = (row_offset + sx as usize) * 4;
                    if let Some(&[r, g, b, a]) = src.rgba.get(idx..idx + 4) {
                        let af = f64::from(a) / 255.0;
                        sum_r += f64::from(r) * af * w;
                        sum_g += f64::from(g) * af * w;
                        sum_b += f64::from(b) * af * w;
                        sum_a += af * w;
                        sum_w += w;
                    }
                }
            }

            let pixel = if sum_w > 0.0 && sum_a > 1e-6 {
                let out_a = ((sum_a / sum_w) * 255.0).round().clamp(0.0, 255.0) as u8;
                let out_r = (sum_r / sum_a).round().clamp(0.0, 255.0) as u8;
                let out_g = (sum_g / sum_a).round().clamp(0.0, 255.0) as u8;
                let out_b = (sum_b / sum_a).round().clamp(0.0, 255.0) as u8;
                [out_r, out_g, out_b, out_a]
            } else {
                [0, 0, 0, 0]
            };

            let out_idx = (dy as usize * dst_stride + dx as usize) * 4;
            if let Some(slot) = out.get_mut(out_idx..out_idx + 4) {
                slot.copy_from_slice(&pixel);
            }
        }
    }

    Some(out)
}

fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_gemini_loads_with_six_valid_png_data_uris() {
        let Some(gemini) = builtin_gemini() else {
            panic!("built-in gemini pack should load");
        };
        assert_eq!(gemini.id, DEFAULT_MASCOT_PACK);
        assert!(gemini.builtin);
        assert!(gemini.width > 0 && gemini.width <= MAX_PREVIEW_WIDTH);
        assert!(gemini.height > 0 && gemini.height <= MAX_PREVIEW_HEIGHT);
        assert_eq!(gemini.frames.len(), 6);
        assert!(gemini.names.contains_key("zh"));

        for frame in &gemini.frames {
            let Some(encoded) = frame.strip_prefix("data:image/png;base64,") else {
                panic!("frame must be a PNG data URI");
            };
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
                panic!("frame must contain valid base64");
            };
            let Some(decoded) = decode_png_rgba(&bytes) else {
                panic!("frame must decode as a valid PNG");
            };
            assert!(decoded.width > 0 && decoded.height > 0);
            assert!(decoded.height <= MAX_PREVIEW_HEIGHT);
        }
    }

    #[test]
    fn import_autogenerates_pack_json_and_remove_cleans_up()
    -> Result<(), Box<dyn std::error::Error>> {
        let root =
            std::env::temp_dir().join(format!("muelle-hd-mascots-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let source_dir = root.join("source").join("My Cute Pet");
        let packs_root = root.join("packs");
        fs::create_dir_all(&source_dir)?;
        fs::write(source_dir.join("idle.png"), BUILTIN_GEMINI_NEUTRAL)?;
        fs::write(source_dir.join("wave.png"), BUILTIN_GEMINI_HAPPY_STEP)?;

        let imported = import_pack_from_dir(&source_dir, &packs_root)?;
        assert_eq!(imported.id, "my-cute-pet");
        assert_eq!(imported.name, "My Cute Pet");
        assert!(!imported.builtin);
        assert_eq!(imported.frames.len(), 6);

        let listed = list_packs_in(&packs_root);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, DEFAULT_MASCOT_PACK);
        assert_eq!(listed[1].id, "my-cute-pet");

        assert!(remove_pack_from(&packs_root, DEFAULT_MASCOT_PACK).is_err());
        remove_pack_from(&packs_root, "my-cute-pet")?;
        assert_eq!(list_packs_in(&packs_root).len(), 1);

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
