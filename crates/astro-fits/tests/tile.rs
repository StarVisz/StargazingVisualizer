use astro_fits::{
    FitsError, FitsImage, MAX_LEVEL, TILE_SIZE, TileInfo, level_size, overview_level, tile_grid,
};
use std::fs;
use std::path::Path;

fn pad_card(raw: &[u8]) -> [u8; 80] {
    assert!(raw.len() <= 80, "FITS-Karte länger als 80 Bytes");
    let mut card = [b' '; 80];
    card[..raw.len()].copy_from_slice(raw);
    card
}

fn build_header_block(cards: &[&[u8]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for card in cards {
        bytes.extend_from_slice(&pad_card(card));
    }
    bytes.extend_from_slice(&pad_card(b"END"));
    let padded_len = bytes.len().div_ceil(2880) * 2880;
    bytes.resize(padded_len, b' ');
    bytes
}

fn write_fits_bytes(path: &Path, cards: &[&[u8]], data: &[u8]) {
    let mut bytes = build_header_block(cards);
    bytes.extend_from_slice(data);
    fs::write(path, bytes).unwrap();
}

fn write_f32_fits(path: &Path, width: u32, height: u32, channels: &[&[f32]], extra_cards: &[&[u8]]) {
    let naxis_card = if channels.len() == 1 {
        "NAXIS   =                    2".to_string()
    } else {
        "NAXIS   =                    3".to_string()
    };
    let naxis1_card = format!("NAXIS1  = {width:>20}");
    let naxis2_card = format!("NAXIS2  = {height:>20}");
    let naxis3_card = format!("NAXIS3  = {:>20}", channels.len());

    let mut cards: Vec<&[u8]> = vec![
        b"SIMPLE  =                    T",
        b"BITPIX  =                  -32",
        naxis_card.as_bytes(),
        naxis1_card.as_bytes(),
        naxis2_card.as_bytes(),
    ];
    if channels.len() > 1 {
        cards.push(naxis3_card.as_bytes());
    }
    cards.extend_from_slice(extra_cards);

    let mut data = Vec::with_capacity(width as usize * height as usize * channels.len() * 4);
    for plane in channels {
        assert_eq!(plane.len(), width as usize * height as usize);
        for &v in *plane {
            data.extend_from_slice(&v.to_be_bytes());
        }
    }
    write_fits_bytes(path, &cards, &data);
}

fn write_u16_bzero_fits(path: &Path, width: u32, height: u32, pixels: &[u16], extra_cards: &[&[u8]]) {
    assert_eq!(pixels.len(), width as usize * height as usize);
    let naxis1_card = format!("NAXIS1  = {width:>20}");
    let naxis2_card = format!("NAXIS2  = {height:>20}");
    let mut cards: Vec<&[u8]> = vec![
        b"SIMPLE  =                    T",
        b"BITPIX  =                   16",
        b"NAXIS   =                    2",
        naxis1_card.as_bytes(),
        naxis2_card.as_bytes(),
        b"BZERO   =                32768",
        b"BSCALE  =                    1",
    ];
    cards.extend_from_slice(extra_cards);

    let mut data = Vec::with_capacity(pixels.len() * 2);
    for &u in pixels {
        let stored = (u as i32 - 32768) as i16;
        data.extend_from_slice(&stored.to_be_bytes());
    }
    write_fits_bytes(path, &cards, &data);
}

fn decode_le_f32(bytes: &[u8]) -> Vec<f32> {
    let (chunks, rem) = bytes.as_chunks::<4>();
    assert!(rem.is_empty(), "Byteanzahl kein Vielfaches von 4: {}", bytes.len());
    chunks.iter().map(|chunk| f32::from_le_bytes(*chunk)).collect()
}

fn assert_near(actual: f32, expected: f32, eps: f32) {
    assert!((actual - expected).abs() <= eps, "erwartet {expected} (+/- {eps}), erhalten {actual}");
}

struct Xorshift64(u64);

impl Xorshift64 {
    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn next_f32(&mut self) -> f32 {
        // Wertebereich -0.5..2.5 deckt negative und überbelichtete Werte mit ab.
        (self.next_u32() as f32 / u32::MAX as f32) * 3.0 - 0.5
    }
}

#[test]
fn geometry_level_size_tile_grid_and_overview_level() {
    // 3x2-Beispiel
    assert_eq!(level_size(3, 2, 0), (3, 2));
    assert_eq!(level_size(3, 2, 1), (2, 1));
    assert_eq!(level_size(3, 2, 2), (1, 1));
    assert_eq!(tile_grid(3, 2, 0), (1, 1));
    assert_eq!(tile_grid(3, 2, 1), (1, 1));

    // Typisches Siril-Bild 4.196 x 7.531
    assert_eq!(overview_level(4_196, 7_531, 2048), 2);
    assert_eq!(level_size(4_196, 7_531, 2), (1_049, 1_883));
    assert_eq!(tile_grid(4_196, 7_531, 2), (2, 2));
    assert_eq!(tile_grid(4_196, 7_531, 0), (5, 8));

    // Größtes Mosaik 13.357 x 13.064
    assert_eq!(overview_level(13_357, 13_064, 2048), 3);
    assert_eq!(level_size(13_357, 13_064, 3), (1_670, 1_633));
    assert_eq!(tile_grid(13_357, 13_064, 3), (2, 2));

    // Exakte Kachelgrenzen
    assert_eq!(tile_grid(TILE_SIZE, TILE_SIZE, 0), (1, 1));
    assert_eq!(tile_grid(TILE_SIZE + 1, TILE_SIZE, 0), (2, 1));

    // 1x1
    assert_eq!(level_size(1, 1, 0), (1, 1));
    assert_eq!(level_size(1, 1, MAX_LEVEL), (1, 1));
    assert_eq!(tile_grid(1, 1, 0), (1, 1));
    assert_eq!(overview_level(1, 1, 2048), 0);
    assert_eq!(overview_level(1, 1, 0), 0);

    // u32::MAX ohne Überlauf, inklusive level > MAX_LEVEL
    assert_eq!(level_size(u32::MAX, u32::MAX, 0), (u32::MAX, u32::MAX));
    assert_eq!(level_size(u32::MAX, u32::MAX, 1), (2_147_483_648, 2_147_483_648));
    assert_eq!(level_size(u32::MAX, u32::MAX, MAX_LEVEL), (131_072, 131_072));
    assert_eq!(level_size(u32::MAX, u32::MAX, MAX_LEVEL + 5), (131_072, 131_072));
    assert_eq!(level_size(u32::MAX, u32::MAX, u32::MAX), (131_072, 131_072));
    assert_eq!(tile_grid(u32::MAX, u32::MAX, 0), (4_194_304, 4_194_304));
    assert_eq!(tile_grid(u32::MAX, u32::MAX, MAX_LEVEL), (128, 128));
    assert_eq!(overview_level(u32::MAX, u32::MAX, 2048), MAX_LEVEL);

    // max_side = 0 zählt als 1
    assert_eq!(overview_level(3, 2, 0), 2);
    assert_eq!(overview_level(4, 4, 0), 2);
    assert_eq!(overview_level(5, 1, 0), 3);
    assert_eq!(overview_level(u32::MAX, u32::MAX, 0), MAX_LEVEL);
}

#[test]
fn row_order_bottom_up_and_top_down_levels_0_and_1() {
    let dir = tempfile::tempdir().unwrap();
    let pixels_3x2 = [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0];

    let bu_path = dir.path().join("bu_3x2.fit");
    write_f32_fits(&bu_path, 3, 2, &[&pixels_3x2], &[]);
    let bu = FitsImage::open(&bu_path).unwrap();

    let mut out = Vec::new();
    let info0 = bu.read_tile_le(0, 0, 0, &mut out).unwrap();
    assert_eq!(info0, TileInfo { width: 3, height: 2, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![4.0, 5.0, 6.0, 1.0, 2.0, 3.0]);

    let info1 = bu.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info1, TileInfo { width: 2, height: 1, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![3.0, 4.5]);

    let td_path = dir.path().join("td_3x2.fit");
    write_f32_fits(&td_path, 3, 2, &[&pixels_3x2], &[b"ROWORDER= 'TOP-DOWN'"]);
    let td = FitsImage::open(&td_path).unwrap();

    let info0_td = td.read_tile_le(0, 0, 0, &mut out).unwrap();
    assert_eq!(info0_td, TileInfo { width: 3, height: 2, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);

    let info1_td = td.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info1_td, TileInfo { width: 2, height: 1, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![3.0, 4.5]);

    // 3x3 prüft zusätzlich, dass bei BottomUp der unvollständige Zeilenrand unten am Bildschirm liegt.
    #[rustfmt::skip]
    let pixels_3x3 = [
        10.0_f32, 20.0, 30.0, // gespeicherte Zeile 0
         4.0,      5.0,  6.0, // gespeicherte Zeile 1
         1.0,      2.0,  3.0, // gespeicherte Zeile 2
    ];
    let bu3_path = dir.path().join("bu_3x3.fit");
    write_f32_fits(&bu3_path, 3, 3, &[&pixels_3x3], &[]);
    let bu3 = FitsImage::open(&bu3_path).unwrap();
    let info_bu3 = bu3.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info_bu3, TileInfo { width: 2, height: 2, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![3.0, 4.5, 15.0, 30.0]);

    let td3_path = dir.path().join("td_3x3.fit");
    write_f32_fits(&td3_path, 3, 3, &[&pixels_3x3], &[b"ROWORDER= 'TOP-DOWN'"]);
    let td3 = FitsImage::open(&td3_path).unwrap();
    let info_td3 = td3.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info_td3, TileInfo { width: 2, height: 2, channels: 1 });
    assert_eq!(decode_le_f32(&out), vec![9.75, 18.0, 1.5, 3.0]);
}

#[test]
fn level_0_rgb_2500x1300_matches_channel_and_edge_tile_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let width = 2_500_u32;
    let height = 1_300_u32;
    let pixel_count = width as usize * height as usize;

    let mut rng = Xorshift64(0x1234_5678_9ABC_DEF0);
    let r: Vec<f32> = (0..pixel_count).map(|_| rng.next_f32()).collect();
    let g: Vec<f32> = (0..pixel_count).map(|_| rng.next_f32()).collect();
    let b: Vec<f32> = (0..pixel_count).map(|_| rng.next_f32()).collect();

    let path = dir.path().join("rgb_2500x1300.fit");
    write_f32_fits(&path, width, height, &[&r, &g, &b], &[]);
    let img = FitsImage::open(&path).unwrap();

    assert_eq!(tile_grid(width, height, 0), (3, 2));
    let expected_widths = [1024_u32, 1024, 452];
    let expected_heights = [1024_u32, 276];

    // Alle 6 Kacheln gleichzeitig aus mehreren Threads lesen (prüft auch Sync).
    let tiles: Vec<(u32, u32, TileInfo, Vec<u8>)> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for ty in 0..2_u32 {
            for tx in 0..3_u32 {
                let img_ref = &img;
                handles.push(scope.spawn(move || {
                    let mut buf = Vec::new();
                    let info = img_ref.read_tile_le(0, tx, ty, &mut buf).unwrap();
                    (tx, ty, info, buf)
                }));
            }
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut stitched = [
        vec![0.0_f32; pixel_count],
        vec![0.0_f32; pixel_count],
        vec![0.0_f32; pixel_count],
    ];

    for (tx, ty, info, buf) in tiles {
        let ew = expected_widths[tx as usize];
        let eh = expected_heights[ty as usize];
        assert_eq!(info, TileInfo { width: ew, height: eh, channels: 3 });
        assert_eq!(buf.len(), 3 * ew as usize * eh as usize * 4);

        let vals = decode_le_f32(&buf);
        let tile_plane_len = ew as usize * eh as usize;
        let x0 = (tx * TILE_SIZE) as usize;
        let y0 = (ty * TILE_SIZE) as usize;

        for (ch, dst_ch) in stitched.iter_mut().enumerate() {
            let src_plane = &vals[ch * tile_plane_len..(ch + 1) * tile_plane_len];
            for row in 0..eh as usize {
                let dst_start = (y0 + row) * width as usize + x0;
                let src_start = row * ew as usize;
                dst_ch[dst_start..dst_start + ew as usize]
                    .copy_from_slice(&src_plane[src_start..src_start + ew as usize]);
            }
        }
    }

    for (ch, stitched_ch) in stitched.iter().enumerate() {
        let raw_ch = img.channel(ch as u32).unwrap();
        for screen_y in 0..height as usize {
            let file_y = height as usize - 1 - screen_y;
            let stitched_row = &stitched_ch[screen_y * width as usize..(screen_y + 1) * width as usize];
            let raw_row = &raw_ch[file_y * width as usize..(file_y + 1) * width as usize];
            assert_eq!(stitched_row, raw_row, "Abweichung in Kanal {ch}, Bildschirmzeile {screen_y}");
        }
    }
}

#[test]
fn level_2_interior_and_edge_pixels_hand_verified() {
    let dir = tempfile::tempdir().unwrap();

    // 10x9 BottomUp: Stufe 2 (Faktor 4) hat Größe 3x3.
    // Bildschirmwert an (sx, sy) ist sy * 100 + sx.
    let w = 10_u32;
    let h = 9_u32;
    let mut pixels = vec![0.0_f32; (w * h) as usize];
    for sy in 0..h as usize {
        let file_y = h as usize - 1 - sy;
        for sx in 0..w as usize {
            pixels[file_y * w as usize + sx] = (sy * 100 + sx) as f32;
        }
    }

    let path = dir.path().join("level2_10x9.fit");
    write_f32_fits(&path, w, h, &[&pixels], &[]);
    let img = FitsImage::open(&path).unwrap();

    let mut out = Vec::new();
    let info = img.read_tile_le(2, 0, 0, &mut out).unwrap();
    assert_eq!(info, TileInfo { width: 3, height: 3, channels: 1 });
    let vals = decode_le_f32(&out);

    // Inneres Pixel (1, 1): Bildschirmspalten 4..8, Zeilen 4..8 -> Mittel (404..707) = 555.5
    assert_near(vals[3 + 1], 555.5, 1e-6);
    // Rechter Rand (2, 0): Bildschirmspalten 8..10, Zeilen 0..4 -> Mittel = 158.5
    assert_near(vals[2], 158.5, 1e-6);
    // Unterer Rand (0, 2): Bildschirmspalten 0..4, Zeile 8 -> Mittel (800..803) = 801.5
    assert_near(vals[2 * 3], 801.5, 1e-6);
    // Ecke unten rechts (2, 2): Bildschirmspalten 8..10, Zeile 8 -> Mittel (808, 809) = 808.5
    assert_near(vals[2 * 3 + 2], 808.5, 1e-6);

    // Mehrere Kacheln in Stufe 2: 4101x5 -> Stufe 2 hat 1026x2 (Raster 2x1).
    // Kachel (1, 0) hat Maße 2x2: Spalte 0 fasst 4096..4100 zusammen, Spalte 1 nur 4100.
    let mw = 4_101_u32;
    let mh = 5_u32;
    let mut wide = vec![0.0_f32; (mw * mh) as usize];
    for sy in 0..mh as usize {
        let file_y = mh as usize - 1 - sy;
        for sx in 4_096..mw as usize {
            wide[file_y * mw as usize + sx] = (sy * 10 + (sx - 4_096)) as f32;
        }
    }
    let wide_path = dir.path().join("level2_4101x5.fit");
    write_f32_fits(&wide_path, mw, mh, &[&wide], &[]);
    let wide_img = FitsImage::open(&wide_path).unwrap();

    assert_eq!(tile_grid(mw, mh, 2), (2, 1));
    let info_right = wide_img.read_tile_le(2, 1, 0, &mut out).unwrap();
    assert_eq!(info_right, TileInfo { width: 2, height: 2, channels: 1 });
    let right_vals = decode_le_f32(&out);
    // (0, 0): sy in 0..4 (Mittel 1.5), offset in 0..4 (Mittel 1.5) -> 16.5
    assert_near(right_vals[0], 16.5, 1e-6);
    // (1, 0): sy in 0..4 (Mittel 1.5), offset = 4 -> 19.0
    assert_near(right_vals[1], 19.0, 1e-6);
    // (0, 1): sy = 4, offset in 0..4 (Mittel 1.5) -> 41.5
    assert_near(right_vals[2], 41.5, 1e-6);
    // (1, 1): sy = 4, offset = 4 -> 44.0
    assert_near(right_vals[3], 44.0, 1e-6);
}

#[test]
fn nan_is_skipped_and_all_nan_block_yields_nan() {
    let dir = tempfile::tempdir().unwrap();
    // 5x4 TopDown, Stufe 1 -> 3x2 (prüft volle Blöcke und rechten Teilblock)
    #[rustfmt::skip]
    let pixels = [
        1.0_f32,  2.0,      f32::NAN, f32::NAN, f32::NAN,
        3.0,      f32::NAN, f32::NAN, f32::NAN, 8.0,
        f32::NAN, 10.0,     -4.0,     6.0,      f32::NAN,
        f32::NAN, f32::NAN, 2.0,      f32::NAN, f32::NAN,
    ];
    let path = dir.path().join("nan_5x4.fit");
    write_f32_fits(&path, 5, 4, &[&pixels], &[b"ROWORDER= 'TOP-DOWN'"]);
    let img = FitsImage::open(&path).unwrap();

    let mut out = Vec::new();
    let info = img.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info, TileInfo { width: 3, height: 2, channels: 1 });
    let vals = decode_le_f32(&out);

    assert_near(vals[0], 2.0, 1e-6); // (1 + 2 + 3) / 3
    assert!(vals[1].is_nan()); // 4x NaN
    assert_near(vals[2], 8.0, 1e-6); // rechter Rand: (NaN, 8) -> 8
    assert_near(vals[3], 10.0, 1e-6); // ein gültiger Wert unter drei NaN
    assert_near(vals[4], 4.0 / 3.0, 1e-6); // (-4 + 6 + 2) / 3
    assert!(vals[5].is_nan()); // rechter Rand: (NaN, NaN) -> NaN

    // Stufe 0 behält NaN unverändert bei.
    let info0 = img.read_tile_le(0, 0, 0, &mut out).unwrap();
    assert_eq!(info0, TileInfo { width: 5, height: 4, channels: 1 });
    let vals0 = decode_le_f32(&out);
    assert!(vals0[2].is_nan());
    assert!(vals0[6].is_nan());
    assert_near(vals0[9], 8.0, 1e-6);
}

#[test]
fn u16_bzero_32768_matches_channel_in_unit_range() {
    let dir = tempfile::tempdir().unwrap();
    let w = 5_u32;
    let h = 3_u32;
    #[rustfmt::skip]
    let pixels: [u16; 15] = [
            0, 16384, 32768, 49152, 65535, // gespeicherte Zeile 0 (unten am Bildschirm)
         1000,  2000,  3000,  4000,  5000, // gespeicherte Zeile 1
        65535, 32768, 16384,     0, 10000, // gespeicherte Zeile 2 (oben am Bildschirm)
    ];
    let path = dir.path().join("u16_bzero.fit");
    write_u16_bzero_fits(&path, w, h, &pixels, &[]);
    let img = FitsImage::open(&path).unwrap();

    let ch = img.channel(0).unwrap();

    // Stufe 0 stimmt (nach Zeilenumkehr bei BottomUp) exakt mit channel() überein.
    let mut out = Vec::new();
    let info0 = img.read_tile_le(0, 0, 0, &mut out).unwrap();
    assert_eq!(info0, TileInfo { width: w, height: h, channels: 1 });
    let vals0 = decode_le_f32(&out);
    for sy in 0..h as usize {
        let fy = h as usize - 1 - sy;
        for sx in 0..w as usize {
            assert_eq!(vals0[sy * w as usize + sx].to_bits(), ch[fy * w as usize + sx].to_bits());
        }
    }
    assert_near(vals0[0], 1.0, 1e-6); // 65535 oben links
    assert_near(vals0[2 * w as usize], 0.0, 1e-6); // 0 unten links

    // Stufe 1 (3x2): Mittelwerte der normalisierten 0..1-Werte prüfen.
    let info1 = img.read_tile_le(1, 0, 0, &mut out).unwrap();
    assert_eq!(info1, TileInfo { width: 3, height: 2, channels: 1 });
    let vals1 = decode_le_f32(&out);
    // Block (0, 0): oben links = (65535 + 32768 + 1000 + 2000) / (4 * 65535)
    assert_near(vals1[0], ((65535.0_f64 + 32768.0 + 1000.0 + 2000.0) / 4.0 / 65535.0) as f32, 1e-6);
    // Rechter Rand (2, 0): (10000 + 5000) / (2 * 65535)
    assert_near(vals1[2], ((10000.0_f64 + 5000.0) / 2.0 / 65535.0) as f32, 1e-6);
    // Unterer Rand (0, 1): (0 + 16384) / (2 * 65535)
    assert_near(vals1[3], (16384.0_f64 / 2.0 / 65535.0) as f32, 1e-6);
    // Ecke unten rechts (2, 1): 65535 / 65535 = 1.0
    assert_near(vals1[5], 1.0, 1e-6);
}

#[test]
fn errors_for_invalid_level_and_out_of_range_tiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("small_4x4.fit");
    let pixels = vec![0.5_f32; 16];
    write_f32_fits(&path, 4, 4, &[&pixels], &[]);
    let img = FitsImage::open(&path).unwrap();

    let mut out = vec![0xAA_u8; 16];
    assert!(matches!(img.read_tile_le(16, 0, 0, &mut out), Err(FitsError::Unsupported(_))));
    assert!(matches!(img.read_tile_le(u32::MAX, 0, 0, &mut out), Err(FitsError::Unsupported(_))));
    assert!(matches!(img.read_tile_le(0, 1, 0, &mut out), Err(FitsError::Unsupported(_))));
    assert!(matches!(img.read_tile_le(0, 0, 1, &mut out), Err(FitsError::Unsupported(_))));
    assert!(matches!(img.read_tile_le(0, u32::MAX, u32::MAX, &mut out), Err(FitsError::Unsupported(_))));
    assert!(matches!(img.read_tile_le(MAX_LEVEL, 1, 0, &mut out), Err(FitsError::Unsupported(_))));
}

#[test]
fn reused_buffer_shrinks_to_exact_length_of_smaller_edge_tile() {
    let dir = tempfile::tempdir().unwrap();
    let w = 1_100_u32;
    let h = 1_050_u32;
    let mut pixels = vec![0.25_f32; (w * h) as usize];
    // Markante Werte in der Ecke unten rechts am Bildschirm (bei BottomUp: gespeicherte Zeilen 0..26).
    for fy in 0..26_usize {
        for fx in 1_024..w as usize {
            pixels[fy * w as usize + fx] = 0.75;
        }
    }

    let path = dir.path().join("reuse_1100x1050.fit");
    write_f32_fits(&path, w, h, &[&pixels], &[]);
    let img = FitsImage::open(&path).unwrap();

    let mut buf = Vec::new();
    let full_info = img.read_tile_le(0, 0, 0, &mut buf).unwrap();
    assert_eq!(full_info, TileInfo { width: 1024, height: 1024, channels: 1 });
    assert_eq!(buf.len(), 1024 * 1024 * 4);
    let capacity_after_full = buf.capacity();

    let edge_info = img.read_tile_le(0, 1, 1, &mut buf).unwrap();
    assert_eq!(edge_info, TileInfo { width: 76, height: 26, channels: 1 });
    assert_eq!(buf.len(), 76 * 26 * 4);
    assert!(buf.capacity() >= capacity_after_full);

    let edge_vals = decode_le_f32(&buf);
    assert_eq!(edge_vals.len(), 76 * 26);
    assert!(edge_vals.iter().all(|&v| (v - 0.75).abs() <= 1e-6));
}
