//! Picture anchors for legacy `.xls`, straight from the binary format.
//!
//! Both pure-Rust xls readers extract a workbook's picture *bytes* but not
//! *where* each picture sits, and rxls (which writes the styled .xlsx) does
//! not read pictures at all. So the placement is recovered here:
//!
//! * the Workbook stream is walked record by record (BIFF8): each top-level
//!   substream is one sheet, in `BOUNDSHEET` order; its `MSODRAWING` records
//!   (and the `CONTINUE` records that splice them) concatenate to that
//!   sheet's OfficeArt drawing;
//! * the workbook-globals `MSODRAWINGGROUP` holds the shared picture store
//!   (`OfficeArtBStoreContainer`): one slot per `OfficeArtBSE`, each
//!   followed by its BLIP record;
//! * a picture shape is an `OfficeArtSpContainer` whose shape type is 75;
//!   its `pib` property names the BLIP slot and its `OfficeArtClientAnchor`
//!   gives the cell rectangle (left column, top row, right column, bottom
//!   row).
//!
//! Pictures inside grouped shapes are left unplaced: a group's children
//! live in the group's own coordinate space, and mapping that back to
//! sheet cells needs cell geometry the format does not carry.

use office_oxide::xls::ImageFormat;

/// A picture and the cell rectangle it covers (0-based, inclusive).
#[derive(Debug, Clone)]
pub struct Picture {
    pub sheet: usize,
    pub col_left: u16,
    pub row_top: u16,
    pub col_right: u16,
    pub row_bottom: u16,
    pub format: ImageFormat,
    pub data: Vec<u8>,
}

/// What the walk found.
#[derive(Debug, Default)]
pub struct Pictures {
    pub placed: Vec<Picture>,
    /// Pictures whose bytes were found but whose position could not be
    /// resolved (grouped shapes, missing anchors).
    pub unplaced: usize,
    /// Pictures in a format OOXML cannot embed as-is (metafiles).
    pub unsupported: usize,
}

// BIFF record types.
const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;
const CONTINUE: u16 = 0x003C;
const MSODRAWING: u16 = 0x00EC;
const MSODRAWINGGROUP: u16 = 0x00EB;

// OfficeArt record types ([MS-ODRAW] §2.2.9).
const T_DGG: u16 = 0xF000;
const T_BSTORE: u16 = 0xF001;
const T_DG: u16 = 0xF002;
const T_SPGR: u16 = 0xF003;
const T_SP: u16 = 0xF004;
const T_BSE: u16 = 0xF007;
const T_FSP: u16 = 0xF00A;
const T_FOPT: u16 = 0xF00B;
const T_ANCHOR: u16 = 0xF010;

const SHAPE_PICTURE: u32 = 75;
const PID_PIB: u16 = 260;

/// One entry of the shared picture store.
enum Slot {
    Image((ImageFormat, Vec<u8>)),
    /// EMF/WMF/PICT: bytes present, no OOXML embedding.
    Metafile,
    /// No decodable picture (linked, or an unrecognized encoding).
    Empty,
}

/// One OfficeArt record: `inst` from the version/instance word, the type,
/// the payload, and the whole record (header included) for helpers that
/// expect a bare record.
struct Art<'a> {
    inst: u16,
    kind: u16,
    data: &'a [u8],
    whole: &'a [u8],
}

fn art_records(buf: &[u8]) -> Vec<Art<'_>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(h) = buf.get(pos..pos + 8) {
        let ver_inst = u16::from_le_bytes([h[0], h[1]]);
        let kind = u16::from_le_bytes([h[2], h[3]]);
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        let Some(data) = buf.get(pos + 8..pos + 8 + len) else { break };
        let whole = &buf[pos..pos + 8 + len];
        out.push(Art { inst: ver_inst >> 4, kind, data, whole });
        pos += 8 + len;
    }
    out
}

#[allow(dead_code)]
fn is_blip(kind: u16) -> bool {
    // EMF/WMF/PICT/JPEG/PNG/DIB share 0xF017..0xF01F; TIFF is 0xF029 and
    // the second JPEG encoding 0xF02A (the instance lives in the first word).
    matches!(kind, 0xF017..=0xF01F | 0xF029 | 0xF02A)
}

/// Recover every picture's position from the Workbook stream.
pub fn pictures(workbook: &[u8]) -> Pictures {
    // --- pass 1: split the BIFF stream into the globals drawing and one
    // drawing buffer per sheet.
    let mut globals: Vec<u8> = Vec::new();
    let mut sheets: Vec<Vec<u8>> = Vec::new();
    let mut depth = 0usize;
    // 0 = no chain, 1 = globals drawing, 2 = current sheet's drawing.
    let mut chain = 0u8;
    let mut pos = 0usize;
    while let Some(h) = workbook.get(pos..pos + 4) {
        let kind = u16::from_le_bytes([h[0], h[1]]);
        let len = u16::from_le_bytes([h[2], h[3]]) as usize;
        let Some(payload) = workbook.get(pos + 4..pos + 4 + len) else { break };
        chain = match kind {
            BOF if payload.len() >= 4 => {
                depth += 1;
                // 0x0005 = workbook globals; any other top-level substream
                // is a sheet, in BOUNDSHEET order.
                let dt = u16::from_le_bytes([payload[2], payload[3]]);
                if depth == 1 && dt != 0x0005 {
                    sheets.push(Vec::new());
                }
                0
            }
            EOF => {
                depth = depth.saturating_sub(1);
                0
            }
            MSODRAWINGGROUP if depth == 1 => {
                globals.extend_from_slice(payload);
                1
            }
            MSODRAWING if depth == 1 && !sheets.is_empty() => {
                if let Some(current) = sheets.last_mut() {
                    current.extend_from_slice(payload);
                    2
                } else {
                    0
                }
            }
            CONTINUE if chain == 1 => {
                globals.extend_from_slice(payload);
                1
            }
            CONTINUE if chain == 2 => {
                if let Some(current) = sheets.last_mut() {
                    current.extend_from_slice(payload);
                }
                2
            }
            _ => 0,
        };
        pos += 4 + len;
    }

    if std::env::var_os("XXUN_DEBUG_PICTURES").is_some() {
        eprintln!("globals drawing {} bytes, {} sheets", globals.len(), sheets.len());
        for (i, sh) in sheets.iter().enumerate() {
            let kinds: Vec<String> = art_records(sh)
                .iter()
                .map(|r| format!("{:04X}/{}+{}", r.kind, r.inst, r.data.len()))
                .collect();
            if !kinds.is_empty() {
                eprintln!("  sheet {i}: {} bytes, top-level {:?}", sh.len(), kinds);
            }
        }
    }

    // The store sits inside the OfficeArtDggContainer (0xF000) that the
    // MSODRAWINGGROUP records splice together. Each slot is one
    // OfficeArtBSE; an embedded picture's BLIP follows the BSE header
    // *inside* the same record.
    let mut slots: Vec<Slot> = Vec::new();
    for dgg in art_records(&globals) {
        if dgg.kind != T_DGG {
            continue;
        }
        for store in art_records(dgg.data) {
            if store.kind != T_BSTORE {
                continue;
            }
            for child in art_records(store.data) {
                if child.kind != T_BSE {
                    continue;
                }
                let image = office_oxide::xls::images::extract_images(child.whole)
                    .into_iter()
                    .next()
                    .map(|img| (img.format, img.data));
                slots.push(match image {
                    Some(found) => Slot::Image(found),
                    // btWin32 (first byte of the BSE): 2 EMF, 3 WMF, 4 PICT
                    // are metafiles the extractor does not decode.
                    None if matches!(child.data.first(), Some(2 | 3 | 4)) => Slot::Metafile,
                    None => Slot::Empty,
                });
            }
        }
    }

    // --- pass 3: picture shapes per sheet.
    let debug = std::env::var_os("XXUN_DEBUG_PICTURES").is_some();
    if debug {
        eprintln!(
            "store slots {} (images {}, metafiles {}, empty {})",
            slots.len(),
            slots.iter().filter(|s| matches!(s, Slot::Image(_))).count(),
            slots.iter().filter(|s| matches!(s, Slot::Metafile)).count(),
            slots.iter().filter(|s| matches!(s, Slot::Empty)).count()
        );
    }
    let mut out = Pictures::default();
    for (sheet_idx, drawing) in sheets.iter().enumerate() {
        for top in art_records(drawing) {
            if top.kind != T_DG {
                continue;
            }
            for dg_child in art_records(top.data) {
                if dg_child.kind != T_SPGR {
                    continue;
                }
                for shape in art_records(dg_child.data) {
                    if shape.kind == T_SPGR {
                        // A grouped shape: count its pictures, place none.
                        out.unplaced += count_pictures(shape.data);
                        continue;
                    }
                    if shape.kind != T_SP {
                        continue;
                    }
                    let mut shape_type = 0u32;
                    let mut pib = 0u32;
                    let mut anchor: Option<[u16; 8]> = None;
                    for part in art_records(shape.data) {
                        match part.kind {
                            // The shape type is the FSP record's instance.
                            T_FSP => shape_type = part.inst as u32,
                            T_FOPT => {
                                let n = part.inst as usize;
                                for i in 0..n {
                                    let Some(e) = part.data.get(i * 6..i * 6 + 6) else { break };
                                    let pid = u16::from_le_bytes([e[0], e[1]]) & 0x3FFF;
                                    if pid == PID_PIB {
                                        pib = u32::from_le_bytes([e[2], e[3], e[4], e[5]]);
                                    }
                                }
                            }
                            T_ANCHOR if part.data.len() >= 18 => {
                                let mut a = [0u16; 8];
                                for (j, slot) in a.iter_mut().enumerate() {
                                    *slot = u16::from_le_bytes([
                                        part.data[2 + j * 2],
                                        part.data[3 + j * 2],
                                    ]);
                                }
                                anchor = Some(a);
                            }
                            _ => {}
                        }
                    }
                    if shape_type != SHAPE_PICTURE {
                        continue;
                    }
                    // [colL, dxL, rwT, dyT, colR, dxR, rwB, dyB]
                    let Some(a) = anchor else {
                        out.unplaced += 1;
                        continue;
                    };
                    // pib is 1-based into the store.
                    let slot = usize::try_from(pib)
                        .ok()
                        .and_then(|p| p.checked_sub(1))
                        .and_then(|i| slots.get(i));
                    match slot {
                        Some(Slot::Image((format, data)))
                            if matches!(format, ImageFormat::Png | ImageFormat::Jpeg) =>
                        {
                            out.placed.push(Picture {
                                sheet: sheet_idx,
                                col_left: a[0],
                                row_top: a[2],
                                col_right: a[4],
                                row_bottom: a[6],
                                format: *format,
                                data: data.clone(),
                            });
                        }
                        Some(Slot::Image(_)) | Some(Slot::Metafile) => out.unsupported += 1,
                        Some(Slot::Empty) | None => out.unplaced += 1,
                    }
                }
            }
        }
    }
    out
}

/// Picture shapes anywhere below `buf` (grouped shapes).
fn count_pictures(buf: &[u8]) -> usize {
    art_records(buf)
        .into_iter()
        .map(|rec| match rec.kind {
            T_SPGR => count_pictures(rec.data),
            T_SP => is_picture(rec.data) as usize,
            _ => 0,
        })
        .sum()
}

fn is_picture(buf: &[u8]) -> bool {
    art_records(buf).into_iter().any(|part| {
        part.kind == T_FSP && part.inst as u32 == SHAPE_PICTURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(inst: u16, kind: u16, data: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&(inst << 4).to_le_bytes());
        v.extend_from_slice(&kind.to_le_bytes());
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    fn biff(kind: u16, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&kind.to_le_bytes());
        v.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        v.extend_from_slice(payload);
        v
    }

    /// A picture shape: FSP(type 75), FOPT(pib), client anchor.
    fn picture_shape(pib: u32, rect: [u16; 4]) -> Vec<u8> {
        let mut fsp = Vec::new();
        fsp.extend_from_slice(&1024u32.to_le_bytes());
        fsp.extend_from_slice(&0u32.to_le_bytes());
        let mut fopt = Vec::new();
        for (pid, value) in [(PID_PIB, pib), (261, 0), (95, 0)] {
            fopt.extend_from_slice(&pid.to_le_bytes());
            fopt.extend_from_slice(&value.to_le_bytes());
        }
        let mut anchor = Vec::new();
        anchor.extend_from_slice(&0u16.to_le_bytes()); // flags
        for v in [rect[0], 0, rect[1], 0, rect[2], 0, rect[3], 0] {
            anchor.extend_from_slice(&v.to_le_bytes());
        }
        [
            art(75, T_FSP, &fsp),
            art(3, T_FOPT, &fopt),
            art(0, T_ANCHOR, &anchor),
        ]
        .concat()
    }

    /// A minimal Workbook stream: one BLIP in the store, one sheet whose
    /// drawing payload is split at `split_at` and spliced with a CONTINUE.
    fn workbook_stream(shapes: &[u8], split_at: Option<usize>) -> Vec<u8> {
        let png: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        let mut blip = vec![0u8; 16]; // UID
        blip.push(0); // tag
        blip.extend_from_slice(&png);
        let mut bse = vec![0u8; 36]; // OfficeArtBSE header
        bse[0] = 6; // btWin32: PNG
        bse.extend_from_slice(&art(0x6E, 0xF01E, &blip));
        let dgg = art(0, T_DGG, &art(0, T_BSTORE, &art(5, T_BSE, &bse)));
        let dg = art(0, 0xF008, &[0u8; 8]);
        let drawing = art(0, T_DG, &[dg, art(0, T_SPGR, shapes)].concat());
        let mut sheet_records = biff(MSODRAWING, &drawing[..split_at.unwrap_or(drawing.len())]);
        if let Some(at) = split_at {
            sheet_records.extend_from_slice(&biff(CONTINUE, &drawing[at..]));
        }
        [
            biff(BOF, &[6, 0, 5, 0]),
            biff(MSODRAWINGGROUP, &dgg),
            biff(EOF, &[]),
            biff(BOF, &[6, 0, 0x10, 0]),
            sheet_records,
            biff(EOF, &[]),
        ]
        .concat()
    }

    #[test]
    fn officeart_records_round_trip() {
        let buf = [art(3, 0xF004, &[1, 2, 3]), art(0, 0xF00A, &[9; 8])].concat();
        let recs = art_records(&buf);
        assert_eq!(recs.len(), 2);
        assert_eq!((recs[0].inst, recs[0].kind), (3, 0xF004));
        assert_eq!(recs[1].data, &[9; 8]);
    }

    #[test]
    fn picture_is_placed_on_its_cell_rectangle() {
        let stream = workbook_stream(&art(0, T_SP, &picture_shape(1, [1, 2, 3, 4])), None);
        let found = pictures(&stream);
        assert_eq!(found.placed.len(), 1, "unplaced {} unsupported {}", found.unplaced, found.unsupported);
        let pic = &found.placed[0];
        assert_eq!((pic.sheet, pic.col_left, pic.row_top, pic.col_right, pic.row_bottom), (0, 1, 2, 3, 4));
        assert_eq!(pic.format, ImageFormat::Png);
        assert!(pic.data.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn drawing_spliced_across_continue_records_is_reassembled() {
        let shape = art(0, T_SP, &picture_shape(1, [0, 0, 1, 1]));
        // Split inside the shape's FOPT record.
        let stream = workbook_stream(&shape, Some(20));
        let found = pictures(&stream);
        assert_eq!(found.placed.len(), 1, "unplaced {} unsupported {}", found.unplaced, found.unsupported);
    }

    #[test]
    fn picture_with_no_store_slot_is_unplaced_not_placed() {
        // pib 7 names a slot the store does not have.
        let stream = workbook_stream(&art(0, T_SP, &picture_shape(7, [0, 0, 1, 1])), None);
        let found = pictures(&stream);
        assert!(found.placed.is_empty());
        assert_eq!(found.unplaced, 1);
    }
}
