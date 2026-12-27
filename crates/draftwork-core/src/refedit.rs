// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! A block edited in place (REFEDIT): the contents of an insert become objects of the
//! drawing, the insert is hidden and the other objects cannot be edited until the end.

use crate::document::{Block, Document};
use crate::entity::{Entity, EntityId, EntityKind};
use crate::history::Change;
use draftwork_geom::Affine2;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct RefEdit {
    pub block: String,
    /// The insert being edited (hidden).
    pub insert: EntityId,
    /// From the block to the drawing.
    pub place: Affine2,
    /// The objects of the drawing: anything else is part of the block.
    pub outside: Arc<HashSet<EntityId>>,
    /// Steps of the history before it began.
    pub mark: usize,
    /// The objects of the block, by their places in it.
    pub origin: Arc<Vec<EntityId>>,
}

impl Document {
    /// Can the insert be edited in place? (the message when not)
    pub fn can_refedit(&self, id: EntityId) -> Result<(), &'static str> {
        let Some(EntityKind::Insert(i)) = self.entity(id).map(|e| &e.kind) else { return Err("The object is not a block reference.") };
        let Some(b) = self.block(&i.block) else { return Err("The object is not a block reference.") };
        if b.xref.is_some() {
            return Err("References are edited in their own drawing.");
        }
        if i.mleader.is_some() || b.is_anonymous() {
            return Err("This block cannot be edited in place.");
        }
        if i.rows > 1 || i.columns > 1 || (i.scale.x.abs() - i.scale.y.abs()).abs() > 1e-9 * i.scale.x.abs() || i.scale.x == 0.0 {
            return Err("Blocks in arrays or with different X and Y scales cannot be edited in place.");
        }
        Ok(())
    }

    /// Starts editing in place the block of an insert.
    pub fn begin_refedit(&mut self, id: EntityId) -> Result<(), &'static str> {
        self.can_refedit(id)?;
        let Some(EntityKind::Insert(i)) = self.entity(id).map(|e| e.kind.clone()) else { return Err("The object is not a block reference.") };
        let Some(b) = self.block(&i.block).cloned() else { return Err("The object is not a block reference.") };
        let place = i.transform(b.base, 0, 0);
        let mark = self.history.len();
        let outside: HashSet<EntityId> = self.entities().map(|e| e.id).collect();
        let origin: Vec<EntityId> = b.entities.iter().map(|e| self.add_keeping(e.transformed(&place))).collect();
        self.set_refedit(Some(RefEdit { block: b.name.clone(), insert: id, place, outside: Arc::new(outside), mark, origin: Arc::new(origin) }));
        Ok(())
    }

    /// The objects of the block being edited.
    pub fn refedit_objects(&self) -> Vec<EntityId> {
        let Some(r) = &self.refedit else { return vec![] };
        self.entities().map(|e| e.id).filter(|id| !r.outside.contains(id)).collect()
    }

    /// Ends the editing, storing the block or not. False when there is nothing to store
    /// (the block stays as it was).
    pub fn end_refedit(&mut self, save: bool) -> bool {
        let ids = self.refedit_objects();
        let Some(r) = self.refedit.clone() else { return false };
        let back = r.place.inverse();
        let new: Vec<Entity> = match back {
            Some(t) if save => ids.iter().filter_map(|id| self.entity(*id)).map(|e| e.transformed(&t)).collect(),
            _ => vec![],
        };
        for id in &ids {
            self.erase(*id);
        }
        let stored = save && !new.is_empty();
        if stored {
            self.edit_tables(|d| {
                let Some(old) = d.block(&r.block).cloned() else { return };
                d.insert_block(Block { entities: new, ..old });
            });
            // The dimensions tied to its objects follow them.
            let places: Vec<Option<usize>> = r.origin.iter().map(|o| ids.iter().position(|i| i == o)).collect();
            self.block_edited(&r.block, &places);
        }
        // The whole editing is one step: what happened to the contents on the way would
        // leave them loose in the drawing when undone.
        let mut changes: Vec<Change> = self.history.take_after(r.mark).into_iter().flat_map(|t| t.changes).collect();
        if let Some(tx) = &mut self.tx {
            changes.append(&mut tx.changes);
            changes.retain(|c| match c {
                Change::Added { entity, .. } | Change::Removed { entity, .. } => r.outside.contains(&entity.id),
                Change::Modified { before, .. } => r.outside.contains(&before.id),
                _ => true,
            });
            tx.changes = changes;
        }
        self.set_refedit(None);
        stored || !save
    }

    /// Objects that cannot be edited now, whatever their layer.
    pub(crate) fn outside_refedit(&self, id: EntityId) -> bool {
        self.refedit.as_ref().is_some_and(|r| r.outside.contains(&id))
    }

    /// The insert edited in place is not shown.
    pub(crate) fn hidden_by_refedit(&self, id: EntityId) -> bool {
        self.refedit.as_ref().is_some_and(|r| r.insert == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{Insert, Line};
    use draftwork_geom::{Point2, Vec2};

    fn p(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    fn drawing() -> (Document, EntityId, EntityId, EntityId) {
        let mut d = Document::new();
        let mut b = Block::new("B", p(1.0, 0.0));
        b.entities.push(Entity::new(Line::new(p(1.0, 0.0), p(11.0, 0.0))));
        d.insert_block(b);
        let mut i = Insert::new("B", p(100.0, 50.0));
        i.scale = Vec2::new(2.0, 2.0);
        i.rotation = std::f64::consts::FRAC_PI_2;
        let a = d.add(Entity::new(i));
        let other = d.add(Entity::new(Insert::new("B", p(500.0, 0.0))));
        let line = d.add(Entity::new(Line::new(p(0.0, 0.0), p(1.0, 1.0))));
        d.clear_history();
        (d, a, other, line)
    }

    #[test]
    fn edited_saved_and_undone() {
        let (mut d, a, other, line) = drawing();
        d.begin("REFEDIT");
        d.begin_refedit(a).unwrap();
        d.commit();
        let ids = d.refedit_objects();
        assert_eq!(ids.len(), 1);
        assert!(d.bbox_of(ids[0]).max.approx_eq(p(100.0, 70.0), 1e-9), "{:?}", d.bbox_of(ids[0]));
        // Hidden, out of reach; the contents and what is drawn now are not.
        assert!(!d.is_visible(d.entity(a).unwrap()) && d.is_locked(line) && !d.is_locked(ids[0]));
        assert_eq!(d.pick(p(100.0, 60.0), 0.1), Some(ids[0]));
        d.begin("LINE");
        let new = d.add(Entity::new(Line::new(p(100.0, 50.0), p(80.0, 50.0))));
        d.commit();
        assert!(!d.is_locked(new));
        d.begin("REFCLOSE");
        assert!(d.end_refedit(true));
        d.commit();
        assert_eq!(d.entity_count(), 3);
        let b = d.block("B").unwrap();
        assert_eq!(b.entities.len(), 2);
        let EntityKind::Line(l) = &b.entities[1].kind else { panic!() };
        assert!(l.start.approx_eq(p(1.0, 0.0), 1e-9) && l.end.approx_eq(p(1.0, 10.0), 1e-9), "{l:?}");
        // The other insert shows it too.
        assert!((d.bbox_of(other).max.y - 10.0).abs() < 1e-9);
        assert!(d.is_visible(d.entity(a).unwrap()) && !d.is_locked(line));
        // One step, that leaves nothing behind.
        d.undo();
        assert_eq!((d.block("B").unwrap().entities.len(), d.entity_count(), d.can_undo()), (1, 3, false));
        d.redo();
        assert_eq!((d.block("B").unwrap().entities.len(), d.entity_count()), (2, 3));
    }

    #[test]
    fn discarded_or_emptied() {
        for save in [false, true] {
            let (mut d, a, ..) = drawing();
            d.begin("REFEDIT");
            d.begin_refedit(a).unwrap();
            d.commit();
            for id in d.refedit_objects() {
                d.erase(id);
            }
            d.begin("REFCLOSE");
            assert_eq!(d.end_refedit(save), !save);
            d.commit();
            assert!(!d.can_undo());
            assert_eq!((d.block("B").unwrap().entities.len(), d.entity_count()), (1, 3));
        }
    }

    #[test]
    fn refused() {
        let (mut d, a, _, line) = drawing();
        assert!(d.can_refedit(line).is_err());
        d.modify(a, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.scale.x = 3.0;
            }
        });
        assert!(d.can_refedit(a).is_err());
    }

    /// Dimensions tied to objects of the block: they follow them, by their new places;
    /// those of erased objects are no longer tied.
    #[test]
    fn dimensions_follow_the_objects() {
        use crate::assoc::{BlockPath, DimRef, PointRef};
        use crate::dimension::DimGeom;
        let mut d = Document::new();
        let mut b = Block::new("B", p(0.0, 0.0));
        b.entities.push(Entity::new(Line::new(p(0.0, 0.0), p(10.0, 0.0))));
        b.entities.push(Entity::new(Line::new(p(0.0, 5.0), p(20.0, 5.0))));
        d.insert_block(b);
        let ins = d.add(Entity::new(Insert::new("B", p(100.0, 0.0))));
        let linear = |a: Point2, b: Point2| DimGeom::Linear { p1: a, p2: b, line_point: p(0.0, -30.0), angle: 0.0, aligned: false };
        let tie = |slot: u8, i: u32, kind: PointRef| DimRef { slot, id: ins, other: None, kind, segment: 0, param: if kind == PointRef::End { 1.0 } else { 0.0 }, inner: BlockPath::new(&[i]), other_inner: None, viewport: None };
        let first = d.create_dimension(linear(p(100.0, 0.0), p(110.0, 0.0)));
        d.set_references(first, vec![tie(0, 0, PointRef::Start), tie(1, 0, PointRef::End)]);
        let second = d.create_dimension(linear(p(100.0, 5.0), p(120.0, 5.0)));
        d.set_references(second, vec![tie(0, 1, PointRef::Start), tie(1, 1, PointRef::End)]);
        d.clear_history();
        d.begin("REFEDIT");
        d.begin_refedit(ins).unwrap();
        d.commit();
        let ids = d.refedit_objects();
        d.begin("ERASE");
        d.erase(ids[0]);
        d.commit();
        d.begin("STRETCH");
        d.modify(ids[1], |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.end = p(130.0, 5.0);
            }
        });
        d.commit();
        d.begin("REFCLOSE");
        assert!(d.end_refedit(true));
        d.commit();
        let dim = |d: &Document, id| match &d.entity(id).unwrap().kind {
            EntityKind::Dimension(x) => x.clone(),
            _ => panic!(),
        };
        let (a, b) = (dim(&d, first), dim(&d, second));
        assert!(a.assoc.is_empty() && a.def_point3.approx_eq(p(110.0, 0.0), 1e-9));
        assert_eq!(b.assoc.iter().map(|r| r.inner).collect::<Vec<_>>(), [BlockPath::new(&[0]); 2]);
        assert!(b.def_point2.approx_eq(p(100.0, 5.0), 1e-9) && b.def_point3.approx_eq(p(130.0, 5.0), 1e-9), "{:?}", b.def_point3);
        // Undone with the editing.
        d.undo();
        assert_eq!(dim(&d, second).assoc.iter().map(|r| r.inner).collect::<Vec<_>>(), [BlockPath::new(&[1]); 2]);
        assert!(dim(&d, second).def_point3.approx_eq(p(120.0, 5.0), 1e-9));
    }
}
