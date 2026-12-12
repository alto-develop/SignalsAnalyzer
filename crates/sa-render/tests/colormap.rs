//! dB → colour mapping (S-3 Image, S-6 ALC, S-8 palettes) and its consistency with the WGSL
//! shader (same formula, same LUT data source).

use sa_render::colormap::{LUT_SIZE, all_luts};
use sa_render::{BACKGROUND, LevelMap, Palette, render_columns};

const SHADER: &str = include_str!("../src/sonogram.wgsl");
const GPU_RS: &str = include_str!("../src/gpu.rs");

#[test]
fn mapping_is_monotonic_and_clamped() {
    for map in [
        LevelMap::default(),
        LevelMap {
            top_db: -20.0,
            range_db: 30.0,
            alc: false,
        },
        LevelMap {
            top_db: 0.0,
            range_db: 120.0,
            alc: false,
        },
        LevelMap {
            top_db: 10.0,
            range_db: 0.0,
            alc: false,
        }, // treated as 0.1 dB
        LevelMap {
            top_db: 0.0,
            range_db: -5.0,
            alc: false,
        },
        LevelMap {
            top_db: 0.0,
            range_db: 50.0,
            alc: true,
        },
    ] {
        let peak = -12.0;
        let top = if map.alc { peak } else { map.top_db };
        let range = map.range_db.max(0.1);
        let mut prev_t = -1.0f32;
        let mut prev_i = 0usize;
        let mut db = -400.0f32;
        while db < 100.0 {
            let t = map.normalize(db, peak);
            assert!((0.0..=1.0).contains(&t), "{map:?} {db}: {t}");
            assert!(t >= prev_t, "{map:?}: not monotonic at {db}");
            let i = LevelMap::lut_index(t);
            assert!(i >= prev_i && i < LUT_SIZE);
            if db <= top - range {
                assert_eq!(t, 0.0, "{map:?} {db} below Top − Image");
                assert_eq!(i, 0);
            }
            if db >= top {
                assert_eq!(t, 1.0, "{map:?} {db} above Top");
                assert_eq!(i, 255);
            }
            prev_t = t;
            prev_i = i;
            db += 0.37;
        }
    }
    // Floor level (digital silence) is always the bottom colour, also with ALC.
    let alc = LevelMap {
        alc: true,
        ..LevelMap::default()
    };
    assert_eq!(alc.normalize(sa_dsp_floor(), -250.0), 0.0);
    assert_eq!(LevelMap::default().normalize(f32::NEG_INFINITY, 0.0), 0.0);
    assert_eq!(LevelMap::default().normalize(f32::INFINITY, 0.0), 1.0);
    assert_eq!(LevelMap::lut_index(f32::NAN), 0);
    assert_eq!(LevelMap::lut_index(-3.0), 0);
    assert_eq!(LevelMap::lut_index(7.0), 255);
}

fn sa_dsp_floor() -> f32 {
    -300.0
}

#[test]
fn image_range_quantization() {
    // Image = 50 dB: 255 steps → ~0.196 dB per LUT entry; midpoint −25 dB → index 128.
    let m = LevelMap::default();
    assert_eq!(LevelMap::lut_index(m.normalize(-25.0, 0.0)), 128);
    assert_eq!(
        LevelMap::lut_index(m.normalize(-50.0 + 50.0 / 255.0 * 0.49, 0.0)),
        0
    );
    assert_eq!(
        LevelMap::lut_index(m.normalize(-50.0 + 50.0 / 255.0 * 0.51, 0.0)),
        1
    );
    // Every LUT index is reachable.
    let mut seen = [false; LUT_SIZE];
    for k in 0..=5000 {
        let db = -50.0 + 50.0 * k as f32 / 5000.0;
        seen[LevelMap::lut_index(m.normalize(db, 0.0))] = true;
    }
    assert!(seen.iter().all(|&s| s));
}

#[test]
fn lut_endpoints_and_shape() {
    for p in Palette::ALL {
        let lut = p.lut();
        assert!(lut.iter().all(|c| c[3] == 255), "{p:?} alpha");
        // The "no data" background (S-7, black as in SA) differs from both ends of the SA
        // palette and from the top of every palette.
        if p == Palette::Sa {
            assert_ne!(lut[0], BACKGROUND, "{p:?}");
        }
        assert_ne!(lut[255], BACKGROUND, "{p:?}");
        // Adjacent entries change smoothly (no jumps > 1/8 of the range per channel).
        for w in lut.windows(2) {
            // RGB only; alpha is checked above.
            for (ch, (&a, &b)) in w[0].iter().zip(&w[1]).take(3).enumerate() {
                let d = (i32::from(b) - i32::from(a)).abs();
                assert!(d <= 32, "{p:?}: jump {d} in channel {ch}");
            }
        }
    }
    let g = Palette::Grayscale.lut();
    for (i, c) in g.iter().enumerate() {
        assert_eq!(*c, [i as u8, i as u8, i as u8, 255]);
    }
    // Perceptual palettes: luminance increases monotonically (within LUT rounding).
    for p in [Palette::Grayscale, Palette::Viridis, Palette::Inferno] {
        let lut = p.lut();
        let lum = |c: [u8; 4]| {
            0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2])
        };
        for i in 1..LUT_SIZE {
            assert!(
                lum(lut[i]) >= lum(lut[i - 1]) - 1.0,
                "{p:?} luminance drops at {i}"
            );
        }
        assert!(lum(lut[255]) - lum(lut[0]) > 150.0, "{p:?}");
    }
    // Viridis / inferno endpoints close to matplotlib's (#440154 / #fde725, #000004 / #fcffa4).
    let close =
        |a: [u8; 4], b: [u8; 3]| (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= 6);
    assert!(
        close(Palette::Viridis.lut()[0], [0x44, 0x01, 0x54]),
        "{:?}",
        Palette::Viridis.lut()[0]
    );
    assert!(
        close(Palette::Viridis.lut()[255], [0xfd, 0xe7, 0x25]),
        "{:?}",
        Palette::Viridis.lut()[255]
    );
    assert!(
        close(Palette::Inferno.lut()[0], [0x00, 0x00, 0x04]),
        "{:?}",
        Palette::Inferno.lut()[0]
    );
    assert!(
        close(Palette::Inferno.lut()[255], [0xfc, 0xff, 0xa4]),
        "{:?}",
        Palette::Inferno.lut()[255]
    );
    // all_luts rows are the palettes in index order (the GPU texture).
    let all = all_luts();
    assert_eq!(all.len(), Palette::ALL.len() * LUT_SIZE * 4);
    for p in Palette::ALL {
        let row = &all[p.index() * LUT_SIZE * 4..(p.index() + 1) * LUT_SIZE * 4];
        let lut: Vec<u8> = p.lut().into_iter().flatten().collect();
        assert_eq!(row, &lut[..], "{p:?}");
    }
}

#[test]
fn alc_normalizes_each_column_by_its_peak() {
    // 3 columns, 4 bins, very different levels; with ALC every column's peak is the top colour
    // and the same relative level gives the same colour.
    let bins = 4;
    let data = [
        -10.0, -35.0, -60.0, -300.0, // peak −10
        -70.0, -95.0, -120.0, -300.0, // peak −70
        5.0, -20.0, -45.0, -300.0, // peak +5 (above 0 dBFS)
    ];
    let peaks = [-10.0, -70.0, 5.0];
    let alc = LevelMap {
        alc: true,
        ..LevelMap::default()
    };
    let img = render_columns(&data, &peaks, bins, &alc, Palette::Grayscale);
    let px = |x: usize, y: usize| img.pixels[(y * img.width + x) * 4];
    for c in 0..3 {
        assert_eq!(px(c, bins - 1), 255, "col {c} peak"); // bin 0 at the bottom row
        assert_eq!(px(c, bins - 2), 128, "col {c} −25 dB"); // −25 dB rel. peak → mid grey
        assert_eq!(px(c, 0), 0, "col {c} floor");
    }
    // Without ALC: absolute levels; column 2 (+5 dBFS) clamps, column 1 is black.
    let img = render_columns(
        &data,
        &peaks,
        bins,
        &LevelMap::default(),
        Palette::Grayscale,
    );
    let px = |x: usize, y: usize| img.pixels[(y * img.width + x) * 4];
    assert_eq!(px(2, bins - 1), 255);
    assert_eq!(px(1, bins - 1), 0);
    assert_eq!(px(0, bins - 1), LevelMap::lut_index(0.8) as u8);
}

#[test]
fn render_degenerate_sizes() {
    let img = render_columns(&[], &[], 0, &LevelMap::default(), Palette::Sa);
    assert_eq!((img.width, img.height, img.pixels.len()), (0, 0, 0));
    let img = render_columns(&[-3.0], &[-3.0], 1, &LevelMap::default(), Palette::Sa);
    assert_eq!((img.width, img.height), (1, 1));
    let mut png = Vec::new();
    img.write_png(&mut png).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
#[should_panic(expected = "data size mismatch")]
fn render_size_mismatch_is_caught() {
    let _ = render_columns(&[0.0; 5], &[0.0; 2], 3, &LevelMap::default(), Palette::Sa);
}

/// The shader implements the same level formula, quantization and LUT addressing as the CPU
/// code, and the GPU LUT texture is filled from `all_luts()` with palette rows by `index()`.
#[test]
fn shader_matches_cpu_mapping() {
    let code: String = SHADER
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let norm: String = code.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "let range = max(in.map.y, 0.1);",
        "let top = select(top_db, 0.0, alc);",
        "if (alc) { return db - peak; } return db;",
        "(acc_u - (top - range)) / range",
        "let t = clamp(best, 0.0, 1.0);",
        "let idx = min(i32(floor(t * 255.0 + 0.5)), 255);",
        "let row = i32(in.map.w);",
        "textureLoad(lut_tex, vec2<i32>(idx, row), 0)",
        "let alc = in.map.z > 0.5;",
        "let k = in.scale.x;",
        "let interp = in.scale.y > 0.5;",
    ] {
        assert!(norm.contains(needle), "shader lacks `{needle}`");
    }
    // CPU uses the same constants.
    assert_eq!(LUT_SIZE, 256);
    // Instance map = [top_db, range_db, alc 0/1, palette.index()] — the shader reads x, y, z, w.
    let gpu: String = GPU_RS.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "self.map.top_db, self.map.range_db, if self.map.alc { 1.0 } else { 0.0 }, self.palette.index() as f32,",
        "scale: [ self.scale_k, if self.interp { 1.0 } else { 0.0 }, apron_of(tile) as f32, 0.0, ],",
        "&all_luts(),",
        "let rows = Palette::ALL.len() as u32;",
        "include_str!(\"sonogram.wgsl\")",
    ] {
        assert!(gpu.contains(needle), "gpu.rs lacks `{needle}`");
    }
    // The shader's normalize/quantize path, emulated in f32, equals the CPU path everywhere.
    for map in [
        LevelMap::default(),
        LevelMap {
            top_db: -7.5,
            range_db: 33.3,
            alc: false,
        },
    ] {
        for peak in [-40.0f32, 0.0, 3.0] {
            for k in 0..20_000 {
                let db = -200.0 + k as f32 * 0.0125;
                // dBFS (k ≤ 0): level = db (ALC: db − peak), top = top_db (ALC: 0).
                let (lv, top) = if map.alc {
                    (db - peak, 0.0)
                } else {
                    (db, map.top_db)
                };
                let range = map.range_db.max(0.1);
                let best = (-1.0f32).max((lv - (top - range)) / range);
                let t = best.clamp(0.0, 1.0);
                let idx = ((t * 255.0 + 0.5).floor() as i32).min(255) as usize;
                assert_eq!(
                    idx,
                    LevelMap::lut_index(map.normalize(db, peak)),
                    "{map:?} {db}"
                );
            }
        }
    }
}
