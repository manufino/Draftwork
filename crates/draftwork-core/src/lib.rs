// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! # draftwork-core
//!
//! 2D CAD document model: entities, tables (layers, linetypes, styles),
//! blocks, Undo/Redo history, object snaps and display list generation.
//!
//! This crate depends neither on file formats nor on the user interface.

pub mod assoc;
pub mod color;
pub mod dimension;
pub mod document;
pub mod entity;
pub mod fields;
pub mod geometry;
pub mod group;
pub mod history;
pub mod mleader;
pub mod mtext;
pub mod dynamic;
pub mod units;
pub mod preserve;
pub mod refedit;
pub mod render;
pub mod shx;
pub mod snap;
pub mod spatial;
pub mod style;
pub mod text;
pub mod tolerance;
pub mod xref;

pub use assoc::{BlockPath, DimRef, PointRef};
pub use color::{Color, Rgb};
pub use dimension::{ARROWS, AngleUnit, DimGeom, DimStyle, LinearUnit, arrow_label, arrow_name};
pub use document::{Block, Document, DrawingProperties, Header};
pub use entity::*;
pub use geometry::SnapKind;
pub use group::{Group, LayoutGroup, change_selection};
pub use snap::{OsnapModes, SnapHit};
pub use style::{Layer, LineWeight, Linetype, TextStyle};
pub use units::Ucs;

pub use draftwork_geom as geom;
