// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Reads the DWG files of the local test folder `dxf_dwg/` (not versioned) with the
//! native reader. The test does nothing when the folder is missing.

use std::path::Path;

#[test]
#[ignore = "slow: the local drawings; cargo test -- --ignored"]
fn native_reader_decodes_local_samples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dxf_dwg");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("dwg"))
        {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        let (_, stats) = draftwork_dwg::native::to_dxf(&data)
            .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        assert_eq!(stats.failed, 0, "{}: {stats:?}", path.display());
        let (doc, _) = draftwork_dwg::native::read_document(&data).unwrap();
        assert!(doc.entity_count() > 0, "{}", path.display());
    }
}
