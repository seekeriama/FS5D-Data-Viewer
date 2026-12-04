//! AI suggestion of the target type from the defect images.
//!
//! A model folder is made by the training scripts (fs5d_ai/train.py) and holds:
//!   defect_model.onnx  inputs  image f32 [N, 6, crop, crop] (raw grey 0..255), size f32 [N, 2]
//!                      output  prob  f32 [N, classes] (softmax)
//!   model.json         classes, per-type thresholds, input description, cross-validation figures
//! Two engines, chosen when building: tract (pure Rust, CPU only, nothing to install; feature `cpu`, the default) or
//! ONNX Runtime with DirectML (feature `gpu`: any DirectX 12 GPU, else the CPU; onnxruntime.dll and DirectML.dll
//! next to the exe). Both give the same probabilities (float rounding apart).
//! A suggestion is "accepted" when its probability reaches the threshold of the suggested type; otherwise it is
//! Uncertain and the defect is left to the user.

use crate::defectbin::Gray;
use serde_json::Value as J;
use std::path::{Path, PathBuf};

#[cfg(not(any(feature = "cpu", feature = "gpu")))]
compile_error!("build with the `cpu` (default) or the `gpu` feature");

pub const MODEL_FILE: &str = "defect_model.onnx";
pub const META_FILE: &str = "model.json";

pub struct Model {
    pub dir: PathBuf,
    /// folder name, e.g. 20261204_1328
    pub name: String,
    pub classes: Vec<String>,
    /// per class; > 1 = never accepted
    pub thresholds: Vec<f32>,
    pub crop: usize,
    pub channels: usize,
    pub background: Vec<u8>,
    /// cross-validation precision / coverage written by the training (may be missing)
    pub cv_precision: Option<f64>,
    pub cv_coverage: Option<f64>,
    /// where the model runs, for the UI: "CPU", "GPU (DirectML)"...
    pub device: String,
    engine: engine::Engine,
}

/// AI answer for one defect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pred {
    /// index into Model::classes
    pub class: usize,
    pub conf: f32,
    /// conf >= threshold of the class
    pub accepted: bool,
}

/// Model input for one defect.
pub struct Input {
    pub image: Vec<f32>,
    pub size: [f32; 2],
}

impl Model {
    /// Read model.json and defect_model.onnx of a model folder. Errors are bilingual (no UI language here).
    pub fn load(dir: &Path) -> Result<Model, String> {
        let meta_txt = std::fs::read_to_string(dir.join(META_FILE))
            .map_err(|e| format!("Không đọc được {META_FILE} / cannot read {META_FILE}: {e}"))?;
        let meta: J = serde_json::from_str(&meta_txt).map_err(|e| format!("{META_FILE} hỏng / damaged {META_FILE}: {e}"))?;
        let classes: Vec<String> = meta
            .get("classes")
            .and_then(|c| c.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        if classes.is_empty() {
            return Err(format!("{META_FILE} không có danh sách type / {META_FILE} has no classes"));
        }
        let th = meta.get("thresholds");
        let thresholds: Vec<f32> = classes
            .iter()
            .map(|c| th.and_then(|t| t.get(c)).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(1.01))
            .collect();
        let inp = meta.get("input");
        let num = |k: &str, d: u64| inp.and_then(|i| i.get(k)).and_then(|x| x.as_u64()).unwrap_or(d) as usize;
        let crop = num("crop", 112);
        let channels = num("channels", 6);
        let background: Vec<u8> = inp
            .and_then(|i| i.get("background"))
            .and_then(|b| b.as_array())
            .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(128.0).round().clamp(0.0, 255.0) as u8).collect())
            .unwrap_or_default();
        if !(8..=1024).contains(&crop) || channels == 0 || channels > 16 || background.len() != channels {
            return Err(format!("{META_FILE}: mô tả đầu vào không hợp lệ / invalid input description (crop {crop}, channels {channels})"));
        }
        let load_err = |e: String| format!("Không nạp được {MODEL_FILE} / cannot load {MODEL_FILE}: {e}");
        let (engine, device) = engine::Engine::load(&dir.join(MODEL_FILE), channels, crop).map_err(load_err)?;
        let f = |k: &str| meta.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite());
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let m = Model {
            dir: dir.to_path_buf(),
            name,
            classes,
            thresholds,
            crop,
            channels,
            background,
            cv_precision: f("cv_precision"),
            cv_coverage: f("cv_coverage"),
            device,
            engine,
        };
        // one dry run: a model with other inputs / outputs fails here, not later in the background
        let test = m.predict(&[m.blank_input()])?;
        if test.len() != 1 || test[0].len() != m.classes.len() {
            return Err(format!("{MODEL_FILE}: số đầu ra khác số type / outputs do not match the classes"));
        }
        Ok(m)
    }

    fn blank_input(&self) -> Input {
        Input { image: vec![0.0; self.channels * self.crop * self.crop], size: [0.0, 0.0] }
    }

    /// Short text for the UI: name, types, figures of the cross-validation.
    pub fn summary(&self) -> String {
        let mut s = format!("{} · {} · {}", self.name, self.device, self.classes.join(", "));
        if let (Some(p), Some(c)) = (self.cv_precision, self.cv_coverage) {
            s += &format!(" · precision {:.1}%, coverage {:.1}%", p * 100.0, c * 100.0);
        }
        s
    }

    /// Model input from the channel images of a defect (same steps as train.py): centre crop / pad with the
    /// background level to crop x crop at the native resolution; size = ln(w) - 4.5, ln(h) - 4.5.
    pub fn input(&self, ch: &[Gray]) -> Result<Input, String> {
        prepare(ch, self.crop, &self.background)
    }

    /// Class probabilities of each input.
    pub fn predict(&self, inputs: &[Input]) -> Result<Vec<Vec<f32>>, String> {
        let k = self.classes.len();
        let plane = self.channels * self.crop * self.crop;
        let batch = engine::BATCH;
        let mut out = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(batch) {
            let mut img = vec![0f32; batch * plane];
            let mut size = vec![0f32; batch * 2];
            for (i, x) in chunk.iter().enumerate() {
                if x.image.len() != plane {
                    return Err("kích thước đầu vào sai / wrong input size".into());
                }
                img[i * plane..(i + 1) * plane].copy_from_slice(&x.image);
                size[i * 2..i * 2 + 2].copy_from_slice(&x.size);
            }
            // no output: an empty result, refused below as "outputs do not match the classes"
            let v = self.engine.run(img, size, self.channels, self.crop).map_err(|e| format!("Lỗi chạy model / model run failed: {e}"))?;
            if v.len() != batch * k {
                return Err(format!("{MODEL_FILE}: số đầu ra khác số type / outputs do not match the classes"));
            }
            for i in 0..chunk.len() {
                out.push(v[i * k..(i + 1) * k].to_vec());
            }
        }
        Ok(out)
    }

    /// The suggestion from the probabilities of one defect (None when the model gave no finite probability).
    pub fn pred(&self, p: &[f32]) -> Option<Pred> {
        let (class, conf) = p.iter().copied().enumerate().filter(|(_, v)| v.is_finite()).fold((0, f32::MIN), |b, (i, v)| if v > b.1 { (i, v) } else { b });
        if conf == f32::MIN {
            return None;
        }
        let accepted = conf >= self.thresholds.get(class).copied().unwrap_or(1.01);
        Some(Pred { class, conf, accepted })
    }
}

/// Model input from the channel images of a defect (same steps as train.py): centre crop / pad with the background
/// level to crop x crop at the native resolution; size = ln(w) - 4.5, ln(h) - 4.5. One background value per channel.
pub fn prepare(ch: &[Gray], crop: usize, background: &[u8]) -> Result<Input, String> {
    let nc = background.len();
    if ch.len() < nc {
        return Err(format!("{} kênh ảnh, cần {} / {} image channels, {} needed", ch.len(), nc, ch.len(), nc));
    }
    let (w, h) = (ch[0].w, ch[0].h);
    if w == 0 || h == 0 || ch[..nc].iter().any(|g| g.w != w || g.h != h || g.px.len() < w * h) {
        return Err("ảnh rỗng hoặc các kênh khác kích thước / empty image or channels differ in size".into());
    }
    let s = crop;
    let (sy, sx) = (h.saturating_sub(s) / 2, w.saturating_sub(s) / 2);
    let (dy, dx) = (s.saturating_sub(h) / 2, s.saturating_sub(w) / 2);
    let (hh, ww) = (h.min(s), w.min(s));
    let mut image = vec![0f32; nc * s * s];
    for (c, g) in ch[..nc].iter().enumerate() {
        let plane = &mut image[c * s * s..(c + 1) * s * s];
        plane.fill(background[c] as f32);
        for y in 0..hh {
            let src = &g.px[(sy + y) * w + sx..(sy + y) * w + sx + ww];
            let dst = &mut plane[(dy + y) * s + dx..(dy + y) * s + dx + ww];
            for (d, &v) in dst.iter_mut().zip(src) {
                *d = v as f32;
            }
        }
    }
    Ok(Input { image, size: [(w as f32).ln() - 4.5, (h as f32).ln() - 4.5] })
}

#[cfg(not(feature = "gpu"))]
mod engine {
    //! tract: pure Rust, CPU. One run uses one core (the caller runs several at once).
    use std::path::Path;
    use std::sync::Arc;
    use tract_onnx::prelude::*;

    /// Images per model run (the last batch is padded); 8 wastes less padding than 16 for the same speed.
    pub const BATCH: usize = 8;

    pub struct Engine(Arc<TypedRunnableModel>);

    impl Engine {
        pub fn load(path: &Path, channels: usize, crop: usize) -> Result<(Engine, String), String> {
            let onnx = tract_onnx::onnx().model_for_path(path).map_err(|e| e.to_string())?;
            // tract panics (not an error) when an input index does not exist: check the graph first
            if onnx.inputs.len() != 2 || onnx.outputs.is_empty() {
                return Err(super::io_error(onnx.inputs.len(), onnx.outputs.len()));
            }
            let plan = Ok(onnx)
                .and_then(|m| m.with_input_fact(0, f32::fact([BATCH, channels, crop, crop]).into()))
                .and_then(|m| m.with_input_fact(1, f32::fact([BATCH, 2]).into()))
                .and_then(|m| m.into_optimized())
                .and_then(|m| m.into_runnable())
                .map_err(|e| e.to_string())?;
            Ok((Engine(plan), "CPU".into()))
        }

        /// Probabilities of one padded batch, row after row.
        pub fn run(&self, img: Vec<f32>, size: Vec<f32>, channels: usize, crop: usize) -> Result<Vec<f32>, String> {
            let run = || -> TractResult<Vec<f32>> {
                let a = tract_ndarray::Array4::from_shape_vec((BATCH, channels, crop, crop), img)?;
                let b = tract_ndarray::Array2::from_shape_vec((BATCH, 2), size)?;
                let r = self.0.run(tvec!(Tensor::from(a).into(), Tensor::from(b).into()))?;
                let Some(o) = r.first() else { return Ok(vec![]) };
                Ok(o.to_plain_array_view::<f32>()?.iter().copied().collect())
            };
            run().map_err(|e| e.to_string())
        }
    }
}

#[cfg(feature = "gpu")]
mod engine {
    //! ONNX Runtime + DirectML (GPU), else ONNX Runtime on the CPU. onnxruntime.dll / DirectML.dll are loaded from
    //! the exe folder when the exe starts.
    use ort::ep;
    use ort::session::Session;
    use ort::value::Tensor;
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};

    /// Images per model run (the last batch is padded); a fixed size lets DirectML plan the graph once.
    pub const BATCH: usize = 32;

    /// A session runs one batch at a time.
    pub struct Engine(Mutex<Session>);

    fn env() -> Result<&'static ort::environment::Environment, String> {
        static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
        ENV.get_or_init(|| ort::init().with_name("fs5d").build().map_err(|e| e.to_string())).as_ref().map_err(|e| e.clone())
    }

    impl Engine {
        pub fn load(path: &Path, _channels: usize, _crop: usize) -> Result<(Engine, String), String> {
            let env = env()?;
            let build = |gpu: bool| -> Result<Session, String> {
                let mut b = Session::builder(env).map_err(|e| e.to_string())?;
                if gpu {
                    // DirectML needs these two off
                    b = b.with_memory_pattern(false).map_err(|e| e.to_string())?;
                    b = b.with_parallel_execution(false).map_err(|e| e.to_string())?;
                    b = b.with_execution_providers([ep::DirectML::default().build().error_on_failure()]).map_err(|e| e.to_string())?;
                }
                b = b.with_dimension_override("n", BATCH as i64).map_err(|e| e.to_string())?;
                b.commit_from_file(path).map_err(|e| e.to_string())
            };
            let (s, device) = match build(true) {
                Ok(s) => (s, "GPU (DirectML)".to_string()),
                Err(_) => (build(false)?, "CPU (ONNX Runtime)".to_string()),
            };
            if s.inputs().len() != 2 || s.outputs().is_empty() {
                return Err(super::io_error(s.inputs().len(), s.outputs().len()));
            }
            Ok((Engine(Mutex::new(s)), device))
        }

        /// Probabilities of one padded batch, row after row.
        pub fn run(&self, img: Vec<f32>, size: Vec<f32>, channels: usize, crop: usize) -> Result<Vec<f32>, String> {
            let a = Tensor::from_array(([BATCH, channels, crop, crop], img)).map_err(|e| e.to_string())?;
            let b = Tensor::from_array(([BATCH, 2], size)).map_err(|e| e.to_string())?;
            let mut s = self.0.lock().unwrap_or_else(|p| p.into_inner());
            let r = s.run(ort::inputs![a, b]).map_err(|e| e.to_string())?;
            if r.len() == 0 {
                return Ok(vec![]);
            }
            let (_, v) = r[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            Ok(v.to_vec())
        }
    }
}

fn io_error(i: usize, o: usize) -> String {
    format!("{i} đầu vào, {o} đầu ra; cần 2 đầu vào (image, size) / {i} inputs, {o} outputs; 2 inputs (image, size) needed")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FS5D_AI_MODEL=<model folder> FS5D_AI_EXPECT=<csv: bin path, then one probability per class> cargo test ai_matches
    /// (the csv comes from onnxruntime in Python); skipped when the variables are not set.
    #[test]
    fn ai_matches_onnxruntime() {
        let (Ok(dir), Ok(csv)) = (std::env::var("FS5D_AI_MODEL"), std::env::var("FS5D_AI_EXPECT")) else { return };
        let m = Model::load(Path::new(&dir)).unwrap();
        eprintln!("AI engine: {}", m.device);
        let txt = std::fs::read_to_string(&csv).unwrap();
        let mut inputs = vec![];
        let mut want = vec![];
        for l in txt.lines().filter(|l| !l.trim().is_empty()) {
            let f: Vec<&str> = l.split(',').collect();
            let data = std::fs::read(f[0]).unwrap();
            let b = crate::defectbin::parse_bin(&data, true).unwrap();
            inputs.push(m.input(&b.channels).unwrap());
            want.push(f[1..].iter().map(|x| x.trim().parse::<f32>().unwrap()).collect::<Vec<_>>());
        }
        let got = m.predict(&inputs).unwrap();
        let mut maxd = 0f32;
        for (g, w) in got.iter().zip(&want) {
            for (a, b) in g.iter().zip(w) {
                maxd = maxd.max((a - b).abs());
            }
        }
        eprintln!("{} defects, max difference {:e}", got.len(), maxd);
        assert!(maxd < 1e-4, "max difference {maxd}");
    }

    fn img(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Gray {
        Gray { w, h, px: (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| f(x, y)).collect() }
    }

    #[test]
    fn prepare_crop_and_pad() {
        let bg = [128u8, 10];
        // narrower and taller than the crop: centred in x (pad 1 left), cut in y (rows 3..7 of 10, (10 - 4) / 2 = 3)
        let g = img(2, 10, |x, y| (10 * y + x) as u8);
        let i = prepare(&[g.clone(), g], 4, &bg).unwrap();
        let p0 = &i.image[..16];
        assert_eq!(&p0[0..4], &[128.0, 30.0, 31.0, 128.0], "row 0 = source row 3, at x 1..3");
        assert_eq!(&p0[12..16], &[128.0, 60.0, 61.0, 128.0], "row 3 = source row 6");
        assert_eq!(i.image[16], 10.0, "second channel padded with its own background");
        assert!((i.size[0] - (2f32.ln() - 4.5)).abs() < 1e-6 && (i.size[1] - (10f32.ln() - 4.5)).abs() < 1e-6);
        // 1 x 1 image in a 3 x 3 crop: the pixel in the centre
        let one = img(1, 1, |_, _| 7);
        let i = prepare(&[one.clone(), one], 3, &bg).unwrap();
        assert_eq!(&i.image[..9], &[128.0, 128.0, 128.0, 128.0, 7.0, 128.0, 128.0, 128.0, 128.0]);
        // odd sizes: (5 - 2) / 2 = 1 cut on each side like numpy's //
        let g = img(5, 5, |x, y| (10 * y + x) as u8);
        let i = prepare(&[g.clone(), g], 2, &bg).unwrap();
        assert_eq!(&i.image[..4], &[11.0, 12.0, 21.0, 22.0]);
    }

    #[test]
    fn prepare_rejects_bad_images() {
        let bg = [128u8, 128];
        let a = img(4, 4, |_, _| 0);
        assert!(prepare(&[a.clone()], 8, &bg).is_err(), "too few channels");
        assert!(prepare(&[a.clone(), img(3, 4, |_, _| 0)], 8, &bg).is_err(), "channels of different size");
        assert!(prepare(&[img(0, 0, |_, _| 0), img(0, 0, |_, _| 0)], 8, &bg).is_err(), "empty image");
        assert!(prepare(&[a.clone(), Gray { w: 4, h: 4, px: vec![0; 3] }], 8, &bg).is_err(), "short pixel buffer");
    }

    #[test]
    fn missing_model_is_an_error() {
        assert!(Model::load(Path::new("no/such/folder")).is_err());
    }
}
