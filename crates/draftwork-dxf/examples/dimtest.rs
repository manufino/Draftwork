// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Writes a DXF with native dimensions (used to validate the output with AutoCAD).

use draftwork_core::{DimGeom, Document};
use draftwork_geom::Point2;

fn main() {
    let out = std::env::args().nth(1).expect("output path");
    let mut d = Document::new();
    let p = |x, y| Point2::new(x, y);
    d.create_dimension(DimGeom::Linear { p1: p(0.0, 0.0), p2: p(120.0, 0.0), line_point: p(60.0, -15.0), angle: 0.0, aligned: false });
    d.create_dimension(DimGeom::Linear { p1: p(0.0, 60.0), p2: p(40.0, 30.0), line_point: p(0.0, 80.0), angle: p(0.0, 60.0).angle_to(p(40.0, 30.0)), aligned: true });
    d.create_dimension(DimGeom::Radius { center: p(60.0, 30.0), radius: 20.0, text_point: p(90.0, 50.0), chord: None });
    d.create_dimension(DimGeom::Diameter { center: p(60.0, 30.0), radius: 20.0, text_point: p(30.0, 10.0), chord: None });
    d.create_dimension(DimGeom::Angular { vertex: p(0.0, 0.0), a1: 0.0, a2: 1.0, arc_point: p(30.0, 15.0) });
    draftwork_dxf::write_file(&d, &out).expect("write");
}
