//! What an iPhone's Photos app takes. The Shortcut stops at the first thing that Photos refuses, so whatever
//! isn't certain goes to Files instead.
//!
//! The kinds are those that Apple names for every iPhone with iOS 16: https://support.apple.com/148676 for
//! photos and https://support.apple.com/111976 for videos. WebP and AV1 are missing there, and the raw
//! photos of many cameras don't work on all of them.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::picture;

type Four = [u8; 4];

/// H.264, HEVC, MPEG-4 and Motion JPEG.
const VIDEO: [&Four; 5] = [b"avc1", b"avc3", b"hvc1", b"mp4v", b"jpeg"];
/// AAC and MP3, Apple Lossless, FLAC, Dolby, and sound that isn't compressed.
const SOUND: [&Four; 11] =
    [b"mp4a", b"alac", b"fLaC", b"ac-3", b"ec-3", b"lpcm", b"sowt", b"twos", b"in24", b"in32", b"fl32"];

/// Goes by the name, and by what is really in there: names can be wrong.
pub fn takes(name: &str, path: &Path) -> bool {
    let ending = Path::new(name).extension().and_then(|ending| ending.to_str()).unwrap_or("").to_ascii_lowercase();
    let Ok(mut file) = File::open(path) else { return false };
    match ending.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "heif" | "tif" | "tiff" => {
            let mut start = Vec::new();
            let _ = file.by_ref().take(16).read_to_end(&mut start);
            let tiff = start.starts_with(b"II*\0") || start.starts_with(b"MM\0*");
            match if tiff { Some("tif") } else { picture::kind(&start) } {
                Some("jpg") => ending.starts_with('j'),
                Some("heic") => ending.starts_with("hei"),
                kind => kind.is_some_and(|kind| ending.starts_with(kind)),
            }
        }
        "mov" | "mp4" | "m4v" => {
            let tracks = tracks(&mut file);
            let known = |kind: &Four, codecs: &[&Four]| -> Vec<bool> {
                tracks.iter().filter(|track| track.0 == *kind).map(|track| codecs.contains(&&track.1)).collect()
            };
            let (pictures, sounds) = (known(b"vide", &VIDEO), known(b"soun", &SOUND));
            // iPhones add tracks of newer kinds after the first, which older ones skip.
            pictures.first() == Some(&true) && (sounds.is_empty() || sounds.contains(&true))
        }
        _ => false,
    }
}

/// The kind and the codec of each track in an MP4 or MOV file.
fn tracks(file: &mut File) -> Vec<(Four, Four)> {
    let size = file.metadata().map_or(0, |about| about.len());
    let mut found = Vec::new();
    for movie in inside(file, (0, size), b"moov") {
        for media in inside(file, movie, b"trak").into_iter().flat_map(|track| inside(file, track, b"mdia")).collect::<Vec<_>>() {
            let kind = inside(file, media, b"hdlr").first().and_then(|&(start, _)| four(file, start + 8));
            let mut place = vec![media];
            for name in [b"minf", b"stbl", b"stsd"] {
                place = place.into_iter().flat_map(|place| inside(file, place, name)).collect();
            }
            let codec = place.first().and_then(|&(start, _)| four(file, start + 12));
            found.extend(kind.zip(codec));
        }
    }
    found
}

fn four(file: &mut File, at: u64) -> Option<Four> {
    let mut four = Four::default();
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut four).ok().map(|()| four)
}

/// These files are boxes in boxes. Finds those with a name, as where their contents begin and end.
fn inside(file: &mut File, (mut at, end): (u64, u64), wanted: &Four) -> Vec<(u64, u64)> {
    let mut found = Vec::new();
    // A damaged file may have any number of them.
    for _ in 0..1000 {
        let (Some(size), Some(name)) = (four(file, at), four(file, at + 4)) else { break };
        let (size, start) = match u32::from_be_bytes(size) as u64 {
            0 => (end.saturating_sub(at), 8), // up to the end
            1 => {
                let (Some(high), Some(low)) = (four(file, at + 8), four(file, at + 12)) else { break };
                ((u32::from_be_bytes(high) as u64) << 32 | u32::from_be_bytes(low) as u64, 16)
            }
            size => (size, 8),
        };
        if size < start || size > end.saturating_sub(at) {
            break;
        }
        if name == *wanted {
            found.push((at + start, at + size));
        }
        at += size;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_box(name: &str, contents: &[u8]) -> Vec<u8> {
        let mut made = (contents.len() as u32 + 8).to_be_bytes().to_vec();
        made.extend(name.as_bytes());
        made.extend(contents);
        made
    }

    fn track(kind: &str, codec: &str) -> Vec<u8> {
        let list = a_box("stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &a_box(codec, &[0; 20])].concat());
        let handler = a_box("hdlr", &[&[0; 8][..], kind.as_bytes(), &[0; 12]].concat());
        let media = a_box("minf", &a_box("stbl", &list));
        a_box("trak", &[a_box("tkhd", &[0; 30]), a_box("mdia", &[handler, media].concat())].concat())
    }

    fn movie(tracks: &[(&str, &str)]) -> Vec<u8> {
        let tracks: Vec<u8> = tracks.iter().flat_map(|(kind, codec)| track(kind, codec)).collect();
        let mut data = a_box("ftyp", b"isom\0\0\0\0isom");
        data.extend([0, 0, 0, 1]); // a size above 4 GB is possible, so it can have twice the room
        data.extend(b"mdat");
        data.extend(116u64.to_be_bytes());
        data.extend([9; 100]);
        data.extend(a_box("moov", &tracks));
        data
    }

    #[test]
    fn photos_gets_only_what_it_can_show() {
        let file = std::env::temp_dir().join(format!("phonedrop-photos-{}", std::process::id()));
        let is_taken = |name: &str, data: &[u8]| {
            std::fs::write(&file, data).unwrap();
            takes(name, &file)
        };
        let (jpg, webp, heic) = (b"\xff\xd8\xff\xe0 and more bytes", b"RIFF\0\0\0\0WEBPVP8 ", b"\0\0\0\x18ftypheic\0\0\0\0");
        assert!(is_taken("a.JPG", jpg) && is_taken("a.jpeg", jpg) && is_taken("IMG.HEIC", heic) && is_taken("a.png", b"\x89PNG\r\n\x1a\n and") && is_taken("scan.tif", b"II*\0\x08\0\0\0"));
        assert!(!is_taken("a.webp", webp) && !is_taken("a.jpg", webp) && !is_taken("a.png", jpg), "websites often give it the wrong name");
        assert!(!is_taken("raw.dng", b"II*\0\x08\0\0\0") && !is_taken("a.pdf", jpg) && !is_taken("a.jpg", b"") && !is_taken("jpg", jpg));

        let (camera, sound) = (("vide", "hvc1"), ("soun", "mp4a"));
        assert!(is_taken("a.mov", &movie(&[camera, sound])) && is_taken("a.MP4", &movie(&[("vide", "avc1")])));
        assert!(is_taken("spatial.mov", &movie(&[camera, sound, ("soun", "apac"), ("meta", "mebx")])));
        for unknown in ["av01", "vp09", "hev1", "ap4h"] {
            assert!(!is_taken("a.mp4", &movie(&[("vide", unknown), sound])), "{unknown}");
        }
        assert!(!is_taken("a.mp4", &movie(&[camera, ("soun", "Opus")])) && !is_taken("a.mkv", &movie(&[camera])));
        assert!(!is_taken("sound.mp4", &movie(&[sound])) && !is_taken("a.mov", &[7; 5000]));
        let whole = movie(&[camera, sound]);
        assert!(!is_taken("cut off.mov", &whole[..whole.len() - 10]));
        std::fs::remove_file(file).unwrap();
    }
}
