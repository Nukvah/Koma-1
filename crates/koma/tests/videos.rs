//! Videos in photo sets (M10, wave 1): a set's videos are in the catalogue
//! between its photos, read in place from a stored ZIP or put in the blob
//! store, packed with the photos of a photo folder (a folder of videos alone
//! too), and their length and picture size read from the header.

use std::fs;
use std::path::{Path, PathBuf};

use koma::blobs::BlobStore;
use koma::catalog::{Catalog, Size, Video};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-videos-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data/library")).unwrap();
    root
}

/// A made-up MP4: `ms` long at time scale 1000, `w` × `h`, with no picture
/// in it; `seed` makes its bytes its own.
fn mp4(ms: u32, w: u32, h: u32, seed: u8) -> Vec<u8> {
    use mp4_tracer::{Codec, Format, SampleDescription, SampleInfo, TrackSettings, Writer};
    let mut out = Writer::new(std::io::Cursor::new(Vec::new()), Format::Mp4).unwrap();
    let kind = SampleDescription::for_video(Codec::H264, &[1, 2, 3], w, h);
    let track = out.add_track(TrackSettings::new(1000, kind)).unwrap();
    out.write_sample(track, SampleInfo::new(0, ms), &[seed; 4096])
        .unwrap();
    out.finish().unwrap().into_inner()
}

fn summary(v: &[Video]) -> Vec<(String, i64, Option<u64>, Option<Size>)> {
    v.iter()
        .map(|v| (v.name.clone(), v.at, v.duration_ms, v.size))
        .collect()
}

fn book(c: &Catalog, end: &str) -> i64 {
    c.series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .find(|b| b.path.ends_with(end))
        .unwrap_or_else(|| panic!("no book {end}"))
        .id
}

fn bytes_at(data: &std::path::Path, c: &Catalog, id: i64, v: &Video) -> Vec<u8> {
    let blobs = BlobStore::new(data);
    match v.offset {
        Some(at) => {
            let (hash, ext) = c.original(id).unwrap().unwrap();
            let file = fs::read(blobs.path(&hash, &ext)).unwrap();
            file[at as usize..(at + v.length) as usize].to_vec()
        }
        None => fs::read(blobs.path(&v.hash, &v.format)).unwrap(),
    }
}

#[test]
fn a_sets_videos_are_kept_between_its_photos() {
    let root = temp_root("sets");
    let data = root.join("data");
    let lib = data.join("library");
    let clip = mp4(12_500, 1280, 720, 1);
    let other = mp4(3_000, 640, 360, 2);
    let deflated = mp4(4_000, 320, 240, 3);

    // A photo folder: a cover, photos and a video between them.
    let beach = lib.join("Cosplay/Mirelle/Summer Beach/Swimsuit");
    fs::create_dir_all(&beach).unwrap();
    fs::write(beach.join("cover.png"), png::page(60, 90, 1)).unwrap();
    fs::write(beach.join("01.png"), png::page(60, 90, 2)).unwrap();
    fs::write(beach.join("01b.mp4"), &clip).unwrap();
    fs::write(beach.join("02.png"), png::page(60, 90, 3)).unwrap();
    // A folder of videos alone.
    let clips = lib.join("Cosplay/Mirelle/Summer Beach/Clips");
    fs::create_dir_all(&clips).unwrap();
    fs::write(clips.join("a.mp4"), &other).unwrap();
    // A set's ZIP: a stored video first, a deflated one last.
    let mut z = ZipWriter::new();
    z.add("00 intro.mp4", &other, Compression::Stored);
    z.add("01.png", &png::page(60, 90, 4), Compression::Stored);
    z.add("02.png", &png::page(60, 90, 5), Compression::Stored);
    z.add("99 outro.mp4", &deflated, Compression::Deflated);
    fs::write(
        lib.join("Cosplay/Mirelle/Summer Beach/Sailor.zip"),
        z.finish(),
    )
    .unwrap();

    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();

    let sailor = book(&c, "Sailor.zip");
    let v = c.videos_of(sailor).unwrap();
    assert_eq!(
        summary(&v),
        [
            (
                "00 intro.mp4".into(),
                0,
                Some(3_000),
                Some(Size {
                    width: 640,
                    height: 360
                })
            ),
            (
                "99 outro.mp4".into(),
                2,
                Some(4_000),
                Some(Size {
                    width: 320,
                    height: 240
                })
            ),
        ]
    );
    assert!(v[0].offset.is_some(), "a stored video is read in place");
    assert!(
        v[1].offset.is_none(),
        "a deflated one is put in the blob store"
    );
    assert_eq!(bytes_at(&data, &c, sailor, &v[0]), other);
    assert_eq!(bytes_at(&data, &c, sailor, &v[1]), deflated);
    assert_eq!(c.pages(sailor).unwrap().len(), 2);

    let swimsuit = book(&c, "Swimsuit");
    assert_eq!(
        summary(&c.videos_of(swimsuit).unwrap()),
        [(
            "01b.mp4".into(),
            2,
            Some(12_500),
            Some(Size {
                width: 1280,
                height: 720
            })
        )],
        "after the cover and 01"
    );
    let only = book(&c, "Clips");
    assert_eq!(c.pages(only).unwrap().len(), 0);
    assert_eq!(c.videos_of(only).unwrap().len(), 1);

    // Packed with their photos, in the set's order; the loose files go.
    assert_eq!(koma::pack::pack_photo_books(&data, &mut c), 2);
    koma::blobs::free_unused(&data, &c);
    let swimsuit = book(&c, "Swimsuit.zip");
    let v = c.videos_of(swimsuit).unwrap();
    assert!(v[0].offset.is_some() && v[0].file.is_none());
    assert_eq!(bytes_at(&data, &c, swimsuit, &v[0]), clip);
    let (hash, ext) = c.original(swimsuit).unwrap().unwrap();
    let entries = koma::archive::zip::read_file_index(
        &BlobStore::new(&data).path(&hash, &ext),
        &koma::archive::zip::Limits::default(),
    )
    .unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["001 cover.png", "002 01.png", "003 01b.mp4", "004 02.png"]
    );
    let only = book(&c, "Clips.zip");
    let v = c.videos_of(only).unwrap();
    assert_eq!(bytes_at(&data, &c, only, &v[0]), other);
    let _ = fs::remove_dir_all(&root);
}

/// Video thumbnails (docs/video-thumbnails.md): the worker makes a video's
/// thumbnail from its first key frame, kept by the video's hash like a
/// page's copies, in a set's ZIP or in a photo folder. A codec not decoded
/// yet or a header without frames keeps its placeholder, and is
/// not a failure.
#[test]
fn a_videos_thumbnail_is_made_from_its_first_key_frame() {
    let root = temp_root("thumbs");
    let data = root.join("data");
    let lib = data.join("library");
    // Made-up clips: 96 × 64, four flat colours.
    let av1 = include_bytes!("clips/av1.mp4");
    let av1_webm = include_bytes!("clips/av1.webm");
    let h264 = include_bytes!("clips/h264.mp4");
    let header_only = mp4(2_000, 640, 360, 9);
    let mut z = ZipWriter::new();
    z.add("01.png", &png::page(60, 90, 1), Compression::Stored);
    z.add("02 clip.mp4", av1, Compression::Stored);
    z.add("03 clip.mp4", h264, Compression::Stored);
    z.add("04 clip.mp4", &header_only, Compression::Stored);
    fs::create_dir_all(lib.join("Cosplay/Mirelle/Starfall")).unwrap();
    fs::write(
        lib.join("Cosplay/Mirelle/Starfall/Moonforge.zip"),
        z.finish(),
    )
    .unwrap();
    let folder = lib.join("Cosplay/Mirelle/Starfall/Duskward");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("01.png"), png::page(60, 90, 2)).unwrap();
    fs::write(folder.join("02.webm"), av1_webm).unwrap();

    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();

    let blobs = BlobStore::new(&data);
    let set = book(&c, "Moonforge.zip");
    let v = c.videos_of(set).unwrap();
    assert_eq!(v.len(), 3);
    // AV1: a thumbnail at the frame's own size (smaller than the box).
    let (width, height, version) = v[0].thumb.expect("the AV1 video's thumbnail");
    assert_eq!((width, height, version), (96, 64, koma::copies::VERSION));
    for format in ["avif", "jpg"] {
        let path = blobs.copy_path_of(&v[0].hash, koma::copies::Kind::Thumb, 96, version, format);
        assert!(path.exists(), "{}", path.display());
    }
    // H.264 too; a header without frames keeps its placeholder.
    assert_eq!(v[1].thumb, Some((96, 64, koma::copies::VERSION)));
    assert_eq!(v[2].thumb, None);
    // A photo folder's video too, wherever it is read from by then.
    let duskward = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .find(|b| b.path.contains("Duskward"))
        .unwrap()
        .id;
    let w = c.videos_of(duskward).unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].thumb.map(|t| t.0), Some(96));

    // Nothing left to make: a second pass queues nothing.
    assert_eq!(c.queue_copies(koma::copies::VERSION).unwrap(), 0);
    // A video left as unsupported before its decoder came in is tried
    // again; one no decoder of now reads is not.
    let left = |c: &mut Catalog, hash, error: &str| {
        c.store_copies(
            hash,
            koma::copies::VERSION,
            (koma::copies::Screen::default(), false),
            &[],
            Some(error),
        )
        .unwrap();
    };
    left(
        &mut c,
        &v[2].hash,
        "no copies for another kind of video pages",
    );
    assert_eq!(c.queue_copies(koma::copies::VERSION).unwrap(), 0);
    left(
        &mut c,
        &v[1].hash,
        "cannot decode page: H.264 frame: damaged",
    );
    assert_eq!(c.queue_copies(koma::copies::VERSION).unwrap(), 0);
    left(&mut c, &v[1].hash, "no copies for this kind of video pages");
    assert_eq!(c.queue_copies(koma::copies::VERSION).unwrap(), 1);
    // So is one in 4:4:4, in the words of 1.0.1 (here in another set).
    left(
        &mut c,
        &w[0].hash,
        "cannot decode page: H.264 frame: H.264 chroma_format_idc 3 is not supported (4:4:4)",
    );
    assert_eq!(c.queue_copies(koma::copies::VERSION).unwrap(), 1);
    let _ = fs::remove_dir_all(&root);
}

/// Hostile frames are decoded in the sandbox's child (rav1d can abort the
/// process it runs in; every codec alike): a frame with bytes changed is a picture or an
/// error, never the end of the caller. Turned videos come out turned.
#[test]
fn frames_are_decoded_in_the_sandbox() {
    use koma::variants::Limits;
    use koma::video_frame::in_sandbox;
    let root = temp_root("frames");
    fs::create_dir_all(&root).unwrap();
    let clip = include_bytes!("clips/av1.webm");
    let path = root.join("clip.webm");
    fs::write(&path, clip).unwrap();
    let p = in_sandbox(&path, 0, clip.len() as u64, &Limits::default()).unwrap();
    assert_eq!((p.width, p.height, p.gray), (96, 64, false));
    // At an offset in a bigger file, as in a set's ZIP.
    let mut padded = vec![0u8; 100];
    padded.extend_from_slice(include_bytes!("clips/av1-turned.mp4"));
    let turned = root.join("turned.bin");
    fs::write(&turned, &padded).unwrap();
    let p = in_sandbox(&turned, 100, padded.len() as u64 - 100, &Limits::default()).unwrap();
    assert_eq!((p.width, p.height), (64, 96));

    for clip in [
        &clip[..],
        &include_bytes!("clips/h264.mp4")[..],
        &include_bytes!("clips/hevc.mkv")[..],
        &include_bytes!("clips/h264-422.mp4")[..],
        &include_bytes!("clips/h264-444.mp4")[..],
        &include_bytes!("clips/vp8.webm")[..],
        &include_bytes!("clips/vp9.webm")[..],
    ] {
        let f = koma::video::key_frame(clip, 0, clip.len() as u64).unwrap();
        let p = in_sandbox(
            &path_of(&root, clip),
            0,
            clip.len() as u64,
            &Limits::default(),
        );
        assert_eq!(p.map(|p| (p.width, p.height)).ok(), Some((96, 64)));
        let (mut pictures, mut errors) = (0, 0);
        let at = clip.windows(f.data.len()).position(|w| w == f.data);
        let at = at.expect("the frame, as it is in the clip");
        for i in at..at + f.data.len() {
            let mut m = clip.to_vec();
            m[i] ^= 0x5A;
            fs::write(&path, &m).unwrap();
            match in_sandbox(&path, 0, m.len() as u64, &Limits::default()) {
                Ok(p) => {
                    assert!(p.width > 0 && p.height > 0);
                    pictures += 1;
                }
                Err(_) => errors += 1,
            }
        }
        // Every byte of the frame tried; some changes still decode.
        assert_eq!(pictures + errors, f.data.len());
        assert!(errors > 0, "{:?}: {pictures} {errors}", f.codec);
    }
    let _ = fs::remove_dir_all(&root);
}

/// A clip written whole to a file of its own in `root`.
fn path_of(root: &Path, clip: &[u8]) -> PathBuf {
    let path = root.join(format!("whole-{}.bin", clip.len()));
    fs::write(&path, clip).unwrap();
    path
}

/// A set of videos alone takes its cover from its first video with a
/// thumbnail (the thumbnail, never the video), with that picture's colour,
/// and is said to hold videos, not photos.
#[test]
fn a_set_of_videos_alone_has_its_first_thumbnail_as_cover() {
    let root = temp_root("video-cover");
    let data = root.join("data");
    let lib = data.join("library");
    let folder = lib.join("Cosplay/Mirelle/Starfall/Emberline");
    fs::create_dir_all(&folder).unwrap();
    // The first has no frame to show: the second stands as the cover.
    fs::write(folder.join("01.mp4"), mp4(2_000, 640, 360, 9)).unwrap();
    fs::write(folder.join("02.mkv"), include_bytes!("clips/hevc.mkv")).unwrap();
    fs::write(folder.join("03.mp4"), include_bytes!("clips/h264.mp4")).unwrap();

    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();

    let set = book(&c, "Emberline");
    let v = c.videos_of(set).unwrap();
    assert_eq!(v.len(), 3);
    let cover = c.book_cover(set).unwrap().expect("a cover from a video");
    assert_eq!(cover.hash, v[1].hash);
    assert_eq!(
        cover.copy,
        Some(koma::copies::CopyRef::New {
            kind: koma::copies::Kind::Thumb,
            width: 96,
            version: koma::copies::VERSION,
        })
    );
    // Its colour, taken from the thumbnail: the clips' four colours mixed.
    let colour = cover.colour.expect("the cover's colour");
    assert!(colour.starts_with('#') && colour.len() == 7, "{colour}");

    let row = c
        .series_rows("Cosplay", None)
        .unwrap()
        .into_iter()
        .find(|r| r.series.name == "Starfall")
        .unwrap();
    assert_eq!((row.pages, row.videos), (3, 3));
    let _ = fs::remove_dir_all(&root);
}
