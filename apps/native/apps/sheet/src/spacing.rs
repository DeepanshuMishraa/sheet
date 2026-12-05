//! Padding and gap handles on the canvas for a selected auto-layout (flex) frame: a pill in
//! each padding band and in each gap between children. Dragging one previews live and saves
//! one undo step. Padding is written as the full `padding` shorthand so inline longhands can't
//! fight it; ⌥ changes the opposite side too.

use std::collections::BTreeMap;

use sheet_css::style::{Display, FlexDirection};
use sheet_db::Db;
use sheet_model::Node;

use crate::editor::{Editor, fmt_px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spacing {
    /// Padding on one side: 0 top, 1 right, 2 bottom, 3 left.
    Pad(usize),
    Gap,
}

/// A handle: what it changes, the band it sits in (page points), and whether it drags along x.
#[derive(Clone, Debug, PartialEq)]
pub struct Handle {
    pub kind: Spacing,
    pub band: [f32; 4],
    pub along_x: bool,
}

/// `[top, right, bottom, left, gap]` in px.
pub type Values = [f32; 5];

impl Editor {
    /// The selected flex frame's padding and gap in px, as the cascade computed them.
    pub fn spacing_values(&self) -> Option<Values> {
        let id = self.selected.as_deref()?;
        let s = &self.styled.nodes[*self.styled.by_id.get(id)?].style;
        if !matches!(s.display, Display::Flex) || self.doc.element(id).is_none() || self.in_instance.contains(id) {
            return None;
        }
        let row = matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let gap = if row { s.column_gap } else { s.row_gap };
        let f = |l: sheet_css::length::Length| l.fixed().unwrap_or(0.0);
        Some([f(s.padding.top), f(s.padding.right), f(s.padding.bottom), f(s.padding.left), f(gap)])
    }

    /// The handles for the selected flex frame; empty for anything else.
    pub fn spacing_handles(&self) -> Vec<Handle> {
        let Some(id) = self.selected.as_deref() else { return Vec::new() };
        let (Some(v), Some(&b)) = (self.spacing_values(), self.layout.by_node.get(id)) else { return Vec::new() };
        let Some(s) = self.styled.by_id.get(id).map(|&i| &self.styled.nodes[i].style) else { return Vec::new() };
        let [x, y, w, h] = self.layout.boxes[b].rect;
        let [pt, pr, pb, pl, _] = v;
        let mut out = vec![
            Handle { kind: Spacing::Pad(0), band: [x, y, w, pt], along_x: false },
            Handle { kind: Spacing::Pad(1), band: [x + w - pr, y, pr, h], along_x: true },
            Handle { kind: Spacing::Pad(2), band: [x, y + h - pb, w, pb], along_x: false },
            Handle { kind: Spacing::Pad(3), band: [x, y, pl, h], along_x: true },
        ];
        // Gaps between neighbours in the flow, on the same line.
        let row = matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let mut kids: Vec<[f32; 4]> = self
            .index
            .children(id)
            .iter()
            .filter(|c| matches!(self.doc.nodes.get(*c), Some(Node::Element(_))) && self.movable(c).is_none())
            .filter_map(|c| self.layout.by_node.get(c).map(|&i| self.layout.boxes[i].rect))
            .collect();
        kids.sort_by(|a, b| if row { a[0].total_cmp(&b[0]) } else { a[1].total_cmp(&b[1]) });
        for pair in kids.windows(2) {
            let (a, c) = (pair[0], pair[1]);
            if row && c[0] >= a[0] + a[2] - 0.5 {
                out.push(Handle { kind: Spacing::Gap, band: [a[0] + a[2], y + pt, c[0] - a[0] - a[2], h - pt - pb], along_x: true });
            } else if !row && c[1] >= a[1] + a[3] - 0.5 {
                out.push(Handle { kind: Spacing::Gap, band: [x + pl, a[1] + a[3], w - pl - pr, c[1] - a[1] - a[3]], along_x: false });
            }
        }
        out
    }

    /// Starts a handle drag from the current values.
    pub fn begin_spacing(&mut self) {
        self.spacing_start = self.spacing_values();
    }

    /// The styles for `kind` moved `delta` page points from the drag's start (into the frame
    /// grows padding; right or down grows a gap); `mirror` sets the opposite side too.
    pub fn spacing_styles(start: Values, kind: Spacing, delta: f32, mirror: bool) -> BTreeMap<String, Option<String>> {
        match kind {
            Spacing::Pad(side) => {
                // Top and left grow dragging down / right; bottom and right the other way.
                let grow = if side == 0 || side == 3 { delta } else { -delta };
                let mut pads = [start[0], start[1], start[2], start[3]];
                let v = (start[side] + grow).round().max(0.0);
                pads[side] = v;
                if mirror {
                    pads[(side + 2) % 4] = v;
                }
                let shorthand = pads.iter().map(|p| fmt_px(*p)).collect::<Vec<_>>().join(" ");
                let mut out = BTreeMap::from([("padding".to_owned(), Some(shorthand))]);
                for k in ["padding-top", "padding-right", "padding-bottom", "padding-left"] {
                    out.insert(k.to_owned(), None);
                }
                out
            }
            Spacing::Gap => {
                let v = (start[4] + delta).round().max(0.0);
                BTreeMap::from([("gap".to_owned(), Some(fmt_px(v))), ("row-gap".to_owned(), None), ("column-gap".to_owned(), None)])
            }
        }
    }

    pub fn drag_spacing(&mut self, kind: Spacing, delta: f32, mirror: bool) {
        let Some(start) = self.spacing_start else { return };
        self.preview_styles(Self::spacing_styles(start, kind, delta, mirror));
    }

    pub fn end_spacing(&mut self, db: &Db, kind: Spacing, cancelled: bool) {
        self.spacing_start = None;
        self.end_style_preview(db, cancelled, if kind == Spacing::Gap { "Gap" } else { "Padding" });
    }
}
