use astro_fits::{
    ChannelStats, FitsError, FitsImage, Header, Layout, PreviewOptions, PreviewStretch, Rgb8, RowOrder,
    StretchParams, Value, autostretch, channel_stats, encode_jpeg, fits_preview, looks_linear, mtf,
    raster_preview, raster_size,
};
use image::{ExtendedColorType, ImageBuffer, ImageEncoder, ImageFormat, Rgba, RgbaImage};
use std::fs;
use std::io::Cursor;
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
        // FITS speichert vorzeichenlose 16-Bit-Werte als i16 mit Offset -32768.
        let stored = (u as i32 - 32768) as i16;
        data.extend_from_slice(&stored.to_be_bytes());
    }
    write_fits_bytes(path, &cards, &data);
}

fn assert_near(actual: f32, expected: f32, eps: f32) {
    assert!((actual - expected).abs() <= eps, "erwartet {expected} (+/- {eps}), erhalten {actual}");
}

#[test]
fn header_examples_quotes_d_exponent_continue_and_history() {
    let raw = build_header_block(&[
        b"SIMPLE  =                    T / file does conform to FITS standard",
        b"BITPIX  =                  -32 / number of bits per data pixel",
        b"EXPTIME =                  20. / [s]  Exposure time duration",
        b"XPIXSZ  =     1.45000004768371 / [um] Pixel X axis size",
        b"OBJECT  = 'NGC 2237'           / Name of the object of interest",
        b"FILTER  = 'LP      '           / Active filter name",
        b"DATE-OBS= '2026-12-06T03:20:29.350717' / YYYY-MM-DDThh:mm:ss observation start,",
        b"TELESCOP= 'S30 Pro'            / Telescope used to acquire this image",
        b"CDELT1  = -0.000511847767090173 / [deg]  X pixel size",
        b"PLTSOLVD=                    T",
        b"QUOTE   = 'O''Brien''s / Star' / Hinweis mit Hochkomma",
        b"EMPTY   = '        '           / nur Leerzeichen",
        b"DFORMAT =            1.25D-03  / Fortran-Exponent",
        b"DFORMAT2=            -2.5d+02",
        b"LATIN   = 'Gr\xf6\xdfe'          / Latin-1-Umlaute",
        b"LONGSTR = 'Erster Teil &'      / langer Text",
        b"CONTINUE  'zweiter Teil &'     / Fortsetzung 1",
        b"CONTINUE  'dritter Teil   '    / Fortsetzung 2",
        b"HISTORY mean stacking with winsorized sigma clipping rejection (low=3.000 high=3",
        b"HISTORY .000), additive+scaling normalized input, normalized output, image weigh",
        b"HISTORY ting from weighted FWHM, equalized RGB, filter selected",
        b"HISTORY GraXpert AI denoise: strength 0.50",
    ]);

    let header = Header::parse(&raw).unwrap();
    assert_eq!(header.data_offset(), 2880);
    assert_eq!(header.logical("SIMPLE"), Some(true));
    assert_eq!(header.logical("pltsolvd"), Some(true));
    assert_eq!(header.integer("BITPIX"), Some(-32));
    assert_eq!(header.integer("EXPTIME"), Some(20));
    assert_eq!(header.float("EXPTIME"), Some(20.0));
    assert!((header.float("XPIXSZ").unwrap() - 1.45000004768371).abs() < 1e-12);
    assert!((header.float("CDELT1").unwrap() - (-0.000511847767090173)).abs() < 1e-15);
    assert_eq!(header.text("object"), Some("NGC 2237"));
    assert_eq!(header.text("FILTER"), Some("LP"));
    assert_eq!(header.text("DATE-OBS"), Some("2026-12-06T03:20:29.350717"));
    assert_eq!(header.text("TELESCOP"), Some("S30 Pro"));
    assert_eq!(header.text("QUOTE"), Some("O'Brien's / Star"));
    assert_eq!(header.text("EMPTY"), None);
    assert_eq!(header.get("EMPTY"), Some(&Value::Text(String::new())));
    assert!((header.float("DFORMAT").unwrap() - 0.00125).abs() < 1e-12);
    assert!((header.float("DFORMAT2").unwrap() - (-250.0)).abs() < 1e-12);
    assert_eq!(header.text("LATIN"), Some("Größe"));
    assert_eq!(header.text("LONGSTR"), Some("Erster Teil zweiter Teil dritter Teil"));
    assert_eq!(header.integer("XPIXSZ"), None);

    let history = header.history();
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[0],
        "mean stacking with winsorized sigma clipping rejection (low=3.000 high=3.000), \
         additive+scaling normalized input, normalized output, image weighting from weighted FWHM, \
         equalized RGB, filter selected"
    );
    assert_eq!(history[1], "GraXpert AI denoise: strength 0.50");
}

#[test]
fn header_errors_and_long_header_over_5760_bytes() {
    assert!(matches!(Header::parse(b""), Err(FitsError::NotFits)));
    assert!(matches!(Header::parse(b"NOT A FITS FILE AT ALL"), Err(FitsError::NotFits)));

    let mut no_end = Vec::new();
    no_end.extend_from_slice(&pad_card(b"SIMPLE  =                    T"));
    no_end.extend_from_slice(&pad_card(b"BITPIX  =                  -32"));
    no_end.resize(2880, b' ');
    assert!(matches!(Header::parse(&no_end), Err(FitsError::MissingEnd)));

    let dir = tempfile::tempdir().unwrap();
    let long_path = dir.path().join("long_header.fit");
    let mut raw = Vec::new();
    raw.extend_from_slice(&pad_card(b"SIMPLE  =                    T"));
    for i in 0..80 {
        let line = format!("K{i:04}   = {i:>20}");
        raw.extend_from_slice(&pad_card(line.as_bytes()));
    }
    raw.extend_from_slice(&pad_card(b"LASTKEY = 'gefunden'"));
    raw.extend_from_slice(&pad_card(b"END"));
    let padded_len = raw.len().div_ceil(2880) * 2880;
    assert_eq!(padded_len, 8640);
    raw.resize(padded_len, b' ');
    // Dummy-Daten hinter dem Kopf, um sicherzugehen, dass nicht alles gelesen werden muss.
    raw.extend_from_slice(&[0u8; 4096]);
    fs::write(&long_path, &raw).unwrap();

    let header = Header::read_from_path(&long_path).unwrap();
    assert_eq!(header.data_offset(), 8640);
    assert_eq!(header.integer("K0079"), Some(79));
    assert_eq!(header.text("LASTKEY"), Some("gefunden"));
}

#[test]
fn image_float_rgb_u16_bzero_truncated_and_huge_dimensions() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Float-RGB schreiben, channel() und write_channel_le() prüfen
    let rgb_path = dir.path().join("rgb_f32.fit");
    let r = [-0.25_f32, 0.0, 0.5, 1.5, f32::NAN, 2.0];
    let g = [0.1_f32, 0.2, 0.3, 0.4, 0.5, 0.6];
    let b = [1.0_f32, 0.9, 0.8, 0.7, 0.6, 0.5];
    write_f32_fits(&rgb_path, 3, 2, &[&r, &g, &b], &[]);

    let img = FitsImage::open(&rgb_path).unwrap();
    assert_eq!(img.layout().width, 3);
    assert_eq!(img.layout().height, 2);
    assert_eq!(img.layout().channels, 3);
    assert_eq!(img.layout().bitpix, -32);
    assert_eq!(img.layout().row_order, RowOrder::BottomUp);

    let r_read = img.channel(0).unwrap();
    assert_near(r_read[0], -0.25, 1e-6);
    assert_near(r_read[3], 1.5, 1e-6);
    assert!(r_read[4].is_nan());
    assert_near(r_read[5], 2.0, 1e-6);

    let mut le_buf = vec![0u8; 6 * 4];
    img.write_channel_le(1, &mut le_buf).unwrap();
    for (chunk, &expected) in le_buf.as_chunks::<4>().0.iter().zip(g.iter()) {
        let decoded = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert_near(decoded, expected, 1e-6);
    }

    // 2. 16-Bit mit BZERO = 32768
    let u16_path = dir.path().join("u16_bzero.fit");
    let u16_pixels = [0_u16, 16384, 32768, 65535];
    write_u16_bzero_fits(&u16_path, 2, 2, &u16_pixels, &[]);
    let u16_img = FitsImage::open(&u16_path).unwrap();
    let ch = u16_img.channel(0).unwrap();
    assert_near(ch[0], 0.0, 1e-6);
    assert_near(ch[1], 16384.0 / 65535.0, 1e-6);
    assert_near(ch[2], 32768.0 / 65535.0, 1e-6);
    assert_near(ch[3], 1.0, 1e-6);

    // 3. Gekürzte Datei
    let trunc_path = dir.path().join("truncated.fit");
    write_fits_bytes(
        &trunc_path,
        &[
            b"SIMPLE  =                    T",
            b"BITPIX  =                  -32",
            b"NAXIS   =                    2",
            b"NAXIS1  =                   10",
            b"NAXIS2  =                   10",
        ],
        &[0u8; 100],
    );
    assert!(matches!(
        FitsImage::open(&trunc_path),
        Err(FitsError::Truncated { expected: 3280, found: 2980 })
    ));

    // 4. Unsinnige Maße ohne Speicherexplosion (einmal zu kurze Datei, einmal Überlauf im Kopf)
    let huge_path = dir.path().join("huge_dims.fit");
    write_fits_bytes(
        &huge_path,
        &[
            b"SIMPLE  =                    T",
            b"BITPIX  =                  -32",
            b"NAXIS   =                    2",
            b"NAXIS1  =           4000000000",
            b"NAXIS2  =                   10",
        ],
        &[0u8; 64],
    );
    assert!(matches!(FitsImage::open(&huge_path), Err(FitsError::Truncated { .. })));

    let overflow_header = Header::parse(&build_header_block(&[
        b"SIMPLE  =                    T",
        b"BITPIX  =                  -32",
        b"NAXIS   =                    2",
        b"NAXIS1  =           4000000000",
        b"NAXIS2  =           4000000000",
    ]))
    .unwrap();
    assert!(matches!(Layout::from_header(&overflow_header), Err(FitsError::InvalidKeyword("NAXIS1"))));
}

#[test]
fn preview_row_order_bottom_up_and_top_down() {
    let dir = tempfile::tempdir().unwrap();
    let width = 8_u32;
    let height = 8_u32;
    let mut pixels = vec![0.0_f32; (width * height) as usize];
    // Erste gespeicherte Zeile hell, der Rest schwarz.
    pixels[..width as usize].fill(1.0);

    let bottom_up_path = dir.path().join("bottom_up.fit");
    write_f32_fits(&bottom_up_path, width, height, &[&pixels], &[]);
    let img_bu = FitsImage::open(&bottom_up_path).unwrap();
    let preview_bu =
        fits_preview(&img_bu, PreviewOptions { max_side: 16, stretch: PreviewStretch::None }).unwrap();
    assert_eq!(preview_bu.width, 8);
    assert_eq!(preview_bu.height, 8);
    // Oberste Zeile (y = 0) muss dunkel sein, unterste Zeile (y = 7) hell.
    let top_row_bu = &preview_bu.pixels[0..(width as usize * 3)];
    let bot_row_bu = &preview_bu.pixels[((height as usize - 1) * width as usize * 3)..];
    assert!(top_row_bu.iter().all(|&v| v == 0));
    assert!(bot_row_bu.iter().all(|&v| v == 255));

    let top_down_path = dir.path().join("top_down.fit");
    write_f32_fits(&top_down_path, width, height, &[&pixels], &[b"ROWORDER= 'TOP-DOWN'"]);
    let img_td = FitsImage::open(&top_down_path).unwrap();
    assert_eq!(img_td.layout().row_order, RowOrder::TopDown);
    let preview_td =
        fits_preview(&img_td, PreviewOptions { max_side: 16, stretch: PreviewStretch::None }).unwrap();
    let top_row_td = &preview_td.pixels[0..(width as usize * 3)];
    let bot_row_td = &preview_td.pixels[((height as usize - 1) * width as usize * 3)..];
    assert!(top_row_td.iter().all(|&v| v == 255));
    assert!(bot_row_td.iter().all(|&v| v == 0));
}

#[test]
fn downsampled_means_skip_nan_and_drop_remainder_edges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("downsample.fit");
    // 5x5-Bild, factor = 2 -> 2x2-Ausgabe; Spalte 4 und Zeile 4 mit 9999.0 fallen weg.
    #[rustfmt::skip]
    let pixels: Vec<f32> = vec![
        1.0,      2.0,      10.0, 20.0, 9999.0,
        3.0,      f32::NAN, 30.0, 40.0, 9999.0,
        f32::NAN, f32::NAN,  0.0,  0.0, 9999.0,
        f32::NAN, f32::NAN,  4.0,  4.0, 9999.0,
        9999.0,   9999.0,   9999.0, 9999.0, 9999.0,
    ];
    write_f32_fits(&path, 5, 5, &[&pixels], &[]);

    let img = FitsImage::open(&path).unwrap();
    let ds = img.downsampled(2).unwrap();
    assert_eq!(ds.width, 2);
    assert_eq!(ds.height, 2);
    assert_eq!(ds.channels, 1);

    let ch = ds.channel(0);
    assert_near(ch[0], 2.0, 1e-6); // (1 + 2 + 3) / 3
    assert_near(ch[1], 25.0, 1e-6); // (10 + 20 + 30 + 40) / 4
    assert!(ch[2].is_nan()); // alle 4 Pixel NaN
    assert_near(ch[3], 2.0, 1e-6); // (0 + 0 + 4 + 4) / 4
}

#[test]
fn debayer_grbg_produces_expected_pure_colors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bayer_grbg.fit");
    // 6x2 GRBG-Bild -> 3x1 RGB-Blöcke:
    // Block 0 (x=0..2): reines Rot (G=0, R=65535, B=0, G=0)
    // Block 1 (x=2..4): reines Grün (G1=32768, R=0, B=0, G2=65535) -> Mittelwert
    // Block 2 (x=4..6): reines Blau (G=0, R=0, B=65535, G=0)
    #[rustfmt::skip]
    let pixels: Vec<u16> = vec![
        // Zeile 0: G, R | G, R | G, R
        0, 65535,  32768, 0,  0, 0,
        // Zeile 1: B, G | B, G | B, G
        0, 0,      0, 65535,  65535, 0,
    ];
    write_u16_bzero_fits(&path, 6, 2, &pixels, &[b"BAYERPAT= 'GRBG'"]);

    let img = FitsImage::open(&path).unwrap();
    let planar = img.debayer_half().expect("GRBG erkannt").unwrap();
    assert_eq!(planar.width, 3);
    assert_eq!(planar.height, 1);
    assert_eq!(planar.channels, 3);

    let r = planar.channel(0);
    let g = planar.channel(1);
    let b = planar.channel(2);

    // Block 0: reines Rot
    assert_near(r[0], 1.0, 1e-5);
    assert_near(g[0], 0.0, 1e-5);
    assert_near(b[0], 0.0, 1e-5);

    // Block 1: reines Grün (Mittelwert der beiden Grünpixel)
    let expected_g = ((32768.0 / 65535.0) + 1.0) * 0.5;
    assert_near(r[1], 0.0, 1e-5);
    assert_near(g[1], expected_g, 1e-5);
    assert_near(b[1], 0.0, 1e-5);

    // Block 2: reines Blau
    assert_near(r[2], 0.0, 1e-5);
    assert_near(g[2], 0.0, 1e-5);
    assert_near(b[2], 1.0, 1e-5);

    // Vorschau über fits_preview nutzt ebenfalls debayer_half
    let preview = fits_preview(&img, PreviewOptions { max_side: 10, stretch: PreviewStretch::None }).unwrap();
    assert_eq!(preview.width, 3);
    assert_eq!(preview.height, 1);
    assert_eq!(&preview.pixels[0..3], &[255, 0, 0]);
    assert_eq!(preview.pixels[3], 0);
    assert!(preview.pixels[4] > 180);
    assert_eq!(preview.pixels[5], 0);
    assert_eq!(&preview.pixels[6..9], &[0, 0, 255]);
}

#[test]
fn stats_looks_linear_reference_table_and_stretch() {
    let make_stat = |median: f32, madn: f32, zero_fraction: f32, p95: f32| ChannelStats {
        min: 0.0,
        max: 1.0,
        median,
        madn,
        p95,
        zero_fraction,
    };

    // Referenzfälle
    let rosette = [
        make_stat(0.00121, 0.00005, 0.0, 0.0121),
        make_stat(0.0012, 0.00002, 0.0, 0.012),
        make_stat(0.00121, 0.00003, 0.0, 0.0121),
    ];
    assert!(looks_linear(&rosette));

    let pollux = [
        make_stat(0.01039, 0.00139, 0.0, 0.02),
        make_stat(0.00316, 0.0012, 0.0, 0.02),
        make_stat(0.0172, 0.0015, 0.0, 0.02),
    ];
    assert!(looks_linear(&pollux));

    let raw_light = [make_stat(0.01778, 0.00048, 0.0, 0.02)];
    assert!(looks_linear(&raw_light));

    let m100 = [
        make_stat(0.04105, 0.01872, 0.0, 0.4105),
        make_stat(0.04088, 0.01328, 0.0, 0.4088),
        make_stat(0.04138, 0.02123, 0.0, 0.4138),
    ];
    assert!(!looks_linear(&m100));

    let heart = [
        make_stat(0.1046, 0.08311, 0.0, 1.0),
        make_stat(0.0352, 0.04185, 0.0, 0.352),
        make_stat(0.09225, 0.02647, 0.0, 0.9225),
    ];
    assert!(!looks_linear(&heart));

    let andromeda_clipped = [
        make_stat(0.0, 0.0, 0.6, 0.3),
        make_stat(0.0, 0.0, 0.55, 0.3),
        make_stat(0.01917, 0.02843, 0.3, 0.3),
    ];
    assert!(!looks_linear(&andromeda_clipped));
    assert!(!looks_linear(&[]));

    // MTF und Autostretch-Zielhintergrund 0.25
    assert_near(mtf(0.25, 0.25), 0.5, 1e-6);

    let mut linear_channel = Vec::with_capacity(10_200);
    // Leere Ränder (exakte Nullen) dürfen Median/MADN nicht verzerren.
    linear_channel.extend(std::iter::repeat_n(0.0_f32, 200));
    for i in 0..10_000_u32 {
        // Deterministische Verteilung um 0.008 mit kleiner Streuung
        let offset = ((i % 21) as f32 - 10.0) * 0.0001;
        linear_channel.push(0.008 + offset);
    }
    let st = channel_stats(&linear_channel);
    assert!(looks_linear(&[st]));
    let params = autostretch(&[st], false);
    let stretched: Vec<f32> =
        linear_channel.iter().filter(|&&v| v != 0.0).map(|&v| params.apply(0, v)).collect();
    let stretched_stats = channel_stats(&stretched);
    assert!(
        (stretched_stats.median - 0.25).abs() < 0.01,
        "Median nach autostretch war {}",
        stretched_stats.median
    );

    // Randfälle: leer, nur Nullen, Werte < 0 und > 1, NaN — niemals NaN
    let empty_st = channel_stats(&[]);
    assert_eq!(empty_st.median, 0.0);
    assert_eq!(empty_st.madn, 0.0);
    assert_eq!(autostretch(&[empty_st], false), StretchParams::IDENTITY);

    let zeros_st = channel_stats(&[0.0; 64]);
    assert_eq!(zeros_st.median, 0.0);
    assert_eq!(zeros_st.madn, 0.0);
    assert_near(zeros_st.zero_fraction, 1.0, 1e-6);
    assert_eq!(autostretch(&[zeros_st], false), StretchParams::IDENTITY);

    let wild = [-5.0_f32, -0.1, 0.0, 0.3, 1.8, 12.0, f32::NAN, f32::INFINITY];
    let wild_st = channel_stats(&wild);
    assert!(!wild_st.min.is_nan());
    assert!(!wild_st.max.is_nan());
    assert!(!wild_st.median.is_nan());
    assert!(!wild_st.madn.is_nan());
    assert!(!wild_st.p95.is_nan());
    assert!(!wild_st.zero_fraction.is_nan());

    let wild_params = autostretch(&[wild_st], false);
    for &x in &[-10.0_f32, 0.0, 0.5, 2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let out = wild_params.apply(0, x);
        assert!(out.is_finite() && (0.0..=1.0).contains(&out));
        let m = mtf(x, 0.25);
        assert!(m.is_finite() && (0.0..=1.0).contains(&m));
    }
    assert!(mtf(0.5, 0.0).is_finite());
    assert!(mtf(0.5, 1.0).is_finite());
    assert!(mtf(0.5, f32::NAN).is_finite());
}

#[test]
fn raster_jpeg_exif_orientation_6_size_preview_transparency_and_encode() {
    let dir = tempfile::tempdir().unwrap();

    // 24x16-Bild mit rotem 8x8-Block oben links, Rest schwarz, EXIF-Drehung 6 (90° im Uhrzeigersinn).
    let w = 24_u32;
    let h = 16_u32;
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..8 {
        for x in 0..8 {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = 255;
        }
    }

    let orient_field = exif::Field {
        tag: exif::Tag::Orientation,
        ifd_num: exif::In::PRIMARY,
        value: exif::Value::Short(vec![6]),
    };
    let mut exif_writer = exif::experimental::Writer::new();
    let mut exif_buf = Cursor::new(Vec::new());
    exif_writer.push_field(&orient_field);
    exif_writer.write(&mut exif_buf, false).unwrap();

    let mut jpeg_bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, 95);
    encoder.set_exif_metadata(exif_buf.into_inner()).unwrap();
    encoder.encode(&rgb, w, h, ExtendedColorType::Rgb8).unwrap();

    let jpg_path = dir.path().join("rotated_6.jpg");
    fs::write(&jpg_path, &jpeg_bytes).unwrap();

    // Nach 90°-Drehung werden 24x16 zu 16x24.
    assert_eq!(raster_size(&jpg_path).unwrap(), (16, 24));

    let preview = raster_preview(&jpg_path, 100).unwrap();
    assert_eq!(preview.width, 16);
    assert_eq!(preview.height, 24);

    // Der rote Block oben links (x=0..8, y=0..8) wandert bei 90° CW nach oben rechts (x=8..16, y=0..8).
    let sample = |x: u32, y: u32| -> [u8; 3] {
        let idx = ((y * preview.width + x) * 3) as usize;
        [preview.pixels[idx], preview.pixels[idx + 1], preview.pixels[idx + 2]]
    };
    let top_right = sample(12, 4);
    assert!(top_right[0] > 210, "oben rechts muss rot sein: {top_right:?}");
    assert!(top_right[1] < 35);
    assert!(top_right[2] < 35);

    let top_left = sample(4, 4);
    let bottom_left = sample(4, 20);
    let bottom_right = sample(12, 20);
    for px in [top_left, bottom_left, bottom_right] {
        assert!(px[0] < 35 && px[1] < 35 && px[2] < 35, "sollte dunkel sein: {px:?}");
    }

    // Verkleinern hält Seitenverhältnis ein (16x24 mit max_side 12 -> 8x12).
    let scaled = raster_preview(&jpg_path, 12).unwrap();
    assert_eq!((scaled.width, scaled.height), (8, 12));

    // PNG mit Transparenz (8-Bit RGBA) wird auf Schwarz gelegt
    let png_path = dir.path().join("alpha.png");
    let mut rgba = RgbaImage::new(4, 2);
    for x in 0..4 {
        rgba.put_pixel(x, 0, Rgba([255, 255, 255, 0]));
        rgba.put_pixel(x, 1, Rgba([200, 100, 50, 128]));
    }
    rgba.save_with_format(&png_path, ImageFormat::Png).unwrap();
    let alpha_preview = raster_preview(&png_path, 16).unwrap();
    assert_eq!(&alpha_preview.pixels[0..3], &[0, 0, 0]);
    let row1_px = &alpha_preview.pixels[12..15];
    assert_eq!(row1_px, &[100, 50, 25]);

    // 16-Bit-PNG wird korrekt auf 8 Bit gebracht
    let png16_path = dir.path().join("rgb16.png");
    let img16: ImageBuffer<image::Rgb<u16>, Vec<u16>> =
        ImageBuffer::from_pixel(2, 2, image::Rgb([65535, 32768, 0]));
    img16.save_with_format(&png16_path, ImageFormat::Png).unwrap();
    let prev16 = raster_preview(&png16_path, 16).unwrap();
    assert_eq!(&prev16.pixels[0..3], &[255, 128, 0]);

    // encode_jpeg Roundtrip und Fehlerfälle
    let encoded = encode_jpeg(&preview, 85).unwrap();
    assert!(encoded.starts_with(&[0xFF, 0xD8]));
    let out_jpg = dir.path().join("encoded.jpg");
    fs::write(&out_jpg, &encoded).unwrap();
    assert_eq!(raster_size(&out_jpg).unwrap(), (16, 24));

    assert!(encode_jpeg(&preview, 0).is_err());
    assert!(encode_jpeg(&preview, 101).is_err());
    let broken = Rgb8 { width: 4, height: 4, pixels: vec![0; 10] };
    assert!(encode_jpeg(&broken, 85).is_err());
}

#[test]
fn sky_png_fades_towards_every_edge_and_keeps_colours() {
    let (width, height) = (40u32, 20u32);
    let pixels = (0..width * height).flat_map(|i| [(i % 251) as u8, 120, 200]).collect();
    let image = Rgb8 { width, height, pixels };
    let png = astro_fits::encode_png_soft_edges(&image, 5).expect("PNG");
    let decoded = image::load_from_memory(&png).expect("lesbar").into_rgba8();
    assert_eq!(decoded.dimensions(), (width, height));
    let alpha = |x: u32, y: u32| decoded.get_pixel(x, y)[3];
    assert_eq!(alpha(20, 10), 255, "Mitte bleibt undurchsichtig");
    assert!(alpha(0, 10) < 10 && alpha(39, 10) < 10 && alpha(20, 0) < 10 && alpha(20, 19) < 10, "Ränder");
    assert!(alpha(0, 0) <= alpha(0, 10), "Ecken höchstens so deckend wie Kanten");
    assert!(alpha(1, 10) < alpha(2, 10) && alpha(2, 10) < alpha(3, 10), "weicher Anstieg");
    assert_eq!(alpha(5, 10), 255, "ab der Breite der Kante voll deckend");
    let pixel = decoded.get_pixel(7, 3);
    assert_eq!(&pixel.0[..3], &image.pixels[((3 * width + 7) * 3) as usize..][..3], "Farben unverändert");

    let opaque = astro_fits::encode_png_soft_edges(&image, 0).expect("PNG");
    let opaque = image::load_from_memory(&opaque).expect("lesbar").into_rgba8();
    assert!(opaque.pixels().all(|pixel| pixel[3] == 255));
    assert!(astro_fits::encode_png_soft_edges(&Rgb8 { width: 4, height: 4, pixels: vec![0; 10] }, 2).is_err());
}

#[test]
fn preview_size_matches_what_the_previews_deliver() {
    assert_eq!(astro_fits::preview_size(3840, 2160, 1024), (1024, 576));
    assert_eq!(astro_fits::preview_size(2160, 3840, 1024), (576, 1024));
    assert_eq!(astro_fits::preview_size(800, 600, 1024), (800, 600));
    assert_eq!(astro_fits::preview_size(13357, 13064, 8192), (8192, 8012));
    let wide = Rgb8 { width: 64, height: 36, pixels: vec![90; 64 * 36 * 3] };
    let path = std::env::temp_dir().join(format!("sky-size-{}.png", std::process::id()));
    let mut file = Vec::new();
    image::codecs::png::PngEncoder::new(&mut file)
        .write_image(&wide.pixels, 64, 36, ExtendedColorType::Rgb8)
        .expect("PNG");
    fs::write(&path, file).expect("schreiben");
    let preview = raster_preview(&path, 32).expect("Vorschau");
    let _ = fs::remove_file(&path);
    assert_eq!((preview.width, preview.height), astro_fits::preview_size(64, 36, 32));
    let exact = astro_fits::resize_exact(preview, 31, 17).expect("Größe");
    assert_eq!((exact.width, exact.height, exact.pixels.len()), (31, 17, 31 * 17 * 3));
}
