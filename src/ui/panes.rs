//! Split-pane layout tree of one tab. Pure data, no GPUI state, so the
//! split/close/focus logic is unit-testable.

pub use gpui::Axis;

/// Identifies one pane across all tabs of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// The split axis whose divider moves when focusing/resizing this way.
    fn axis(self) -> Axis {
        match self {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }
}

/// Where a dragged pane or tab lands on a pane: one of its sides (the pane
/// is split there) or its middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
    /// Docks to the right of the pane (keeps it simple: no stacking).
    Center,
}

impl DropZone {
    /// Split axis and whether the incoming pane goes first (left/top).
    pub fn placement(self) -> (Axis, bool) {
        match self {
            DropZone::Left => (Axis::Horizontal, true),
            DropZone::Right | DropZone::Center => (Axis::Horizontal, false),
            DropZone::Top => (Axis::Vertical, true),
            DropZone::Bottom => (Axis::Vertical, false),
        }
    }
}

/// Share of a pane's width/height along each side that counts as that side.
pub const EDGE_BAND: f32 = 0.25;

/// The drop zone under the cursor; `x`, `y` relative to the pane (0..1).
/// The nearest side wins inside its band, the rest is the middle.
pub fn drop_zone(x: f32, y: f32) -> DropZone {
    let sides = [
        (x, DropZone::Left),
        (1.0 - x, DropZone::Right),
        (y, DropZone::Top),
        (1.0 - y, DropZone::Bottom),
    ];
    let (dist, zone) = sides
        .into_iter()
        .fold((f32::INFINITY, DropZone::Center), |best, s| {
            if s.0 < best.0 { s } else { best }
        });
    if dist < EDGE_BAND {
        zone
    } else {
        DropZone::Center
    }
}

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;

/// Keeps both sides of a split visible. NaN falls back to an even split.
pub fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_nan() {
        0.5
    } else {
        ratio.clamp(MIN_RATIO, MAX_RATIO)
    }
}

/// `Horizontal`: `a` left, `b` right. `Vertical`: `a` top, `b` bottom.
/// `ratio` is the share of `a`.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneNode {
    Leaf(PaneId),
    Split {
        axis: Axis,
        ratio: f32,
        a: Box<PaneNode>,
        b: Box<PaneNode>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CloseResult {
    /// The tree after removing the pane (the node itself is updated too).
    Remaining(PaneNode),
    /// The closed pane was the last one; the tab should close.
    Empty,
}

/// Pane rectangle in the unit square, used for directional focus.
#[derive(Debug, Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

const EPS: f32 = 1e-4;

impl PaneNode {
    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            PaneNode::Leaf(leaf) => *leaf == id,
            PaneNode::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    /// Leaves in reading order (left/top first).
    pub fn leaves(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<PaneId>) {
        match self {
            PaneNode::Leaf(id) => out.push(*id),
            PaneNode::Split { a, b, .. } => {
                a.collect_leaves(out);
                b.collect_leaves(out);
            }
        }
    }

    /// Splits `target` in two: `target` keeps the left/top half, `new` gets the
    /// other. Returns false if `target` is not in this tree.
    #[cfg(test)]
    pub fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        self.insert(target, PaneNode::Leaf(new), axis, false)
    }

    /// Splits `target` in two halves and puts `node` (a pane or a whole
    /// layout) into the first (`first`: left/top) or the second one.
    /// Returns false if `target` is not in this tree.
    pub fn insert(&mut self, target: PaneId, node: PaneNode, axis: Axis, first: bool) -> bool {
        match self {
            PaneNode::Leaf(id) if *id == target => {
                let old = Box::new(PaneNode::Leaf(target));
                let node = Box::new(node);
                let (a, b) = if first { (node, old) } else { (old, node) };
                *self = PaneNode::Split {
                    axis,
                    ratio: 0.5,
                    a,
                    b,
                };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { a, b, .. } => {
                // `node` is moved into whichever side holds `target`.
                if a.contains(target) {
                    a.insert(target, node, axis, first)
                } else {
                    b.insert(target, node, axis, first)
                }
            }
        }
    }

    /// Docks `node` at `zone` of `target`.
    pub fn dock(&mut self, target: PaneId, node: PaneNode, zone: DropZone) -> bool {
        let (axis, first) = zone.placement();
        self.insert(target, node, axis, first)
    }

    /// Exchanges the places of panes `x` and `y`. False unless both are in
    /// this tree and differ.
    pub fn swap(&mut self, x: PaneId, y: PaneId) -> bool {
        if x == y || !self.contains(x) || !self.contains(y) {
            return false;
        }
        self.remap(&mut |id| {
            if id == x {
                y
            } else if id == y {
                x
            } else {
                id
            }
        });
        true
    }

    /// Number of panes.
    pub fn pane_count(&self) -> usize {
        match self {
            PaneNode::Leaf(_) => 1,
            PaneNode::Split { a, b, .. } => a.pane_count() + b.pane_count(),
        }
    }

    /// Removes `target`; its sibling takes the freed space.
    pub fn close(&mut self, target: PaneId) -> CloseResult {
        if *self == PaneNode::Leaf(target) {
            return CloseResult::Empty;
        }
        self.remove(target);
        CloseResult::Remaining(self.clone())
    }

    fn remove(&mut self, target: PaneId) -> bool {
        let PaneNode::Split { a, b, .. } = self else {
            return false;
        };
        let placeholder = || PaneNode::Leaf(PaneId(u64::MAX));
        let keep = if **a == PaneNode::Leaf(target) {
            Some(std::mem::replace(&mut **b, placeholder()))
        } else if **b == PaneNode::Leaf(target) {
            Some(std::mem::replace(&mut **a, placeholder()))
        } else {
            None
        };
        match keep {
            Some(sibling) => {
                *self = sibling;
                true
            }
            None => a.remove(target) || b.remove(target),
        }
    }

    /// Moves the nearest divider of the matching axis around `target`.
    /// Left/Up shrink the first half, Right/Down grow it. Ratio stays in
    /// [`MIN_RATIO`, `MAX_RATIO`]. Returns false if no such divider exists.
    pub fn resize(&mut self, target: PaneId, dir: Direction, delta: f32) -> bool {
        let PaneNode::Split { axis, ratio, a, b } = self else {
            return false;
        };
        if !a.contains(target) && !b.contains(target) {
            return false;
        }
        if a.resize(target, dir, delta) || b.resize(target, dir, delta) {
            return true;
        }
        if *axis != dir.axis() {
            return false;
        }
        let signed = match dir {
            Direction::Left | Direction::Up => -delta,
            Direction::Right | Direction::Down => delta,
        };
        *ratio = clamp_ratio(*ratio + signed);
        true
    }

    /// Sets the ratio of the split at `path` (from the root, `false` = into
    /// `a`, `true` = into `b`), clamped. Used by divider drags. Returns false
    /// if `path` does not end at a split.
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        match (self, path.split_first()) {
            (PaneNode::Split { ratio: r, .. }, None) => {
                *r = clamp_ratio(ratio);
                true
            }
            (PaneNode::Split { a, b, .. }, Some((&into_b, rest))) => {
                if into_b { b } else { a }.set_ratio(rest, ratio)
            }
            (PaneNode::Leaf(_), _) => false,
        }
    }

    /// Replaces every pane id with `f(id)` (a tab moving to another window
    /// gets that window's ids; the layout stays).
    pub fn remap(&mut self, f: &mut impl FnMut(PaneId) -> PaneId) {
        match self {
            PaneNode::Leaf(id) => *id = f(*id),
            PaneNode::Split { a, b, .. } => {
                a.remap(f);
                b.remap(f);
            }
        }
    }

    fn layout(&self, rect: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            PaneNode::Leaf(id) => out.push((*id, rect)),
            PaneNode::Split { axis, ratio, a, b } => {
                let r = clamp_ratio(*ratio);
                let (ra, rb) = match axis {
                    Axis::Horizontal => (
                        Rect {
                            w: rect.w * r,
                            ..rect
                        },
                        Rect {
                            x: rect.x + rect.w * r,
                            w: rect.w * (1.0 - r),
                            ..rect
                        },
                    ),
                    Axis::Vertical => (
                        Rect {
                            h: rect.h * r,
                            ..rect
                        },
                        Rect {
                            y: rect.y + rect.h * r,
                            h: rect.h * (1.0 - r),
                            ..rect
                        },
                    ),
                };
                a.layout(ra, out);
                b.layout(rb, out);
            }
        }
    }

    /// The pane that touches `from` on side `dir`, picking the one with the
    /// longest shared edge (first in reading order on a tie).
    pub fn neighbor(&self, from: PaneId, dir: Direction) -> Option<PaneId> {
        let mut rects = Vec::new();
        self.layout(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &mut rects,
        );
        let f = rects.iter().find(|(id, _)| *id == from)?.1;
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0);
        let mut best: Option<(PaneId, f32)> = None;
        for (id, c) in &rects {
            if *id == from {
                continue;
            }
            let (touches, shared) = match dir {
                Direction::Left => (
                    (c.x + c.w - f.x).abs() < EPS,
                    overlap(c.y, c.y + c.h, f.y, f.y + f.h),
                ),
                Direction::Right => (
                    (f.x + f.w - c.x).abs() < EPS,
                    overlap(c.y, c.y + c.h, f.y, f.y + f.h),
                ),
                Direction::Up => (
                    (c.y + c.h - f.y).abs() < EPS,
                    overlap(c.x, c.x + c.w, f.x, f.x + f.w),
                ),
                Direction::Down => (
                    (f.y + f.h - c.y).abs() < EPS,
                    overlap(c.x, c.x + c.w, f.x, f.x + f.w),
                ),
            };
            if touches && shared > EPS && best.is_none_or(|(_, s)| shared > s + EPS) {
                best = Some((*id, shared));
            }
        }
        best.map(|(id, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: u64) -> PaneId {
        PaneId(n)
    }

    /// 1 | 2
    /// --+--
    /// 3 | 4
    fn grid() -> PaneNode {
        let mut root = PaneNode::Leaf(p(1));
        assert!(root.split(p(1), Axis::Horizontal, p(2)));
        assert!(root.split(p(1), Axis::Vertical, p(3)));
        assert!(root.split(p(2), Axis::Vertical, p(4)));
        root
    }

    #[test]
    fn split_then_close_restores_single_leaf() {
        let mut root = PaneNode::Leaf(p(1));
        assert!(root.split(p(1), Axis::Horizontal, p(2)));
        assert_eq!(root.leaves(), vec![p(1), p(2)]);
        assert!(!root.split(p(99), Axis::Vertical, p(3)));
        assert_eq!(
            root.close(p(2)),
            CloseResult::Remaining(PaneNode::Leaf(p(1)))
        );
        assert_eq!(root, PaneNode::Leaf(p(1)));

        // Nested: closing an inner pane collapses only its split.
        let mut g = grid();
        let CloseResult::Remaining(rest) = g.close(p(3)) else {
            panic!("grid is not empty after one close");
        };
        assert_eq!(rest.leaves(), vec![p(1), p(2), p(4)]);
        assert_eq!(g, rest);
    }

    #[test]
    fn close_last_leaf_is_empty() {
        let mut root = PaneNode::Leaf(p(7));
        assert_eq!(root.close(p(7)), CloseResult::Empty);

        let mut two = PaneNode::Leaf(p(1));
        two.split(p(1), Axis::Vertical, p(2));
        assert!(matches!(
            two.close(p(1)),
            CloseResult::Remaining(PaneNode::Leaf(PaneId(2)))
        ));
        assert_eq!(two.close(p(2)), CloseResult::Empty);
    }

    #[test]
    fn neighbor_left_right_up_down() {
        let g = grid();
        assert_eq!(g.neighbor(p(1), Direction::Right), Some(p(2)));
        assert_eq!(g.neighbor(p(1), Direction::Down), Some(p(3)));
        assert_eq!(g.neighbor(p(1), Direction::Left), None);
        assert_eq!(g.neighbor(p(1), Direction::Up), None);
        assert_eq!(g.neighbor(p(4), Direction::Left), Some(p(3)));
        assert_eq!(g.neighbor(p(4), Direction::Up), Some(p(2)));
        assert_eq!(g.neighbor(p(4), Direction::Right), None);
        assert_eq!(g.neighbor(p(4), Direction::Down), None);
        assert_eq!(g.neighbor(p(2), Direction::Left), Some(p(1)));
        assert_eq!(g.neighbor(p(3), Direction::Up), Some(p(1)));
        assert_eq!(g.neighbor(p(99), Direction::Up), None);
    }

    #[test]
    fn ratio_clamped_0_1_to_0_9() {
        assert_eq!(clamp_ratio(0.0), MIN_RATIO);
        assert_eq!(clamp_ratio(1.0), MAX_RATIO);
        assert_eq!(clamp_ratio(0.3), 0.3);
        assert_eq!(clamp_ratio(f32::NAN), 0.5);

        let ratio = |n: &PaneNode| match n {
            PaneNode::Split { ratio, .. } => *ratio,
            PaneNode::Leaf(_) => panic!("expected a split"),
        };
        let mut root = PaneNode::Leaf(p(1));
        root.split(p(1), Axis::Horizontal, p(2));
        assert!(root.resize(p(2), Direction::Left, 5.0));
        assert_eq!(ratio(&root), MIN_RATIO);
        assert!(root.resize(p(1), Direction::Right, 5.0));
        assert_eq!(ratio(&root), MAX_RATIO);
        // No vertical divider in a horizontal split.
        assert!(!root.resize(p(1), Direction::Up, 0.1));
    }

    #[test]
    fn set_ratio_by_path() {
        let ratio_at = |n: &PaneNode, path: &[bool]| {
            let mut n = n;
            for &into_b in path {
                let PaneNode::Split { a, b, .. } = n else {
                    panic!("expected a split")
                };
                n = if into_b { b } else { a };
            }
            match n {
                PaneNode::Split { ratio, .. } => *ratio,
                PaneNode::Leaf(_) => panic!("expected a split"),
            }
        };
        let mut g = grid();
        assert!(g.set_ratio(&[], 0.3));
        assert_eq!(ratio_at(&g, &[]), 0.3);
        assert!(g.set_ratio(&[true], 0.95));
        assert_eq!(ratio_at(&g, &[true]), MAX_RATIO);
        assert_eq!(ratio_at(&g, &[false]), 0.5);
        // Paths that end at a leaf or run past one.
        assert!(!g.set_ratio(&[false, false], 0.4));
        assert!(!g.set_ratio(&[true, true, true], 0.4));
    }

    #[test]
    fn dock_at_each_edge() {
        let leaf = |n| PaneNode::Leaf(p(n));
        for (zone, axis, first) in [
            (DropZone::Left, Axis::Horizontal, true),
            (DropZone::Right, Axis::Horizontal, false),
            (DropZone::Center, Axis::Horizontal, false),
            (DropZone::Top, Axis::Vertical, true),
            (DropZone::Bottom, Axis::Vertical, false),
        ] {
            let mut root = leaf(1);
            assert!(root.dock(p(1), leaf(9), zone));
            let (a, b) = if first { (9, 1) } else { (1, 9) };
            assert_eq!(
                root,
                PaneNode::Split {
                    axis,
                    ratio: 0.5,
                    a: Box::new(leaf(a)),
                    b: Box::new(leaf(b)),
                },
                "{zone:?}"
            );
        }
        // Inside a grid only the target's slot changes; a missing target
        // changes nothing.
        let mut g = grid();
        assert!(g.dock(p(4), leaf(9), DropZone::Top));
        assert_eq!(g.leaves(), vec![p(1), p(3), p(2), p(9), p(4)]);
        assert_eq!(g.neighbor(p(9), Direction::Down), Some(p(4)));
        let before = g.clone();
        assert!(!g.dock(p(42), leaf(8), DropZone::Left));
        assert_eq!(g, before);
    }

    #[test]
    fn dock_a_whole_layout() {
        let mut g = grid();
        let mut other = PaneNode::Leaf(p(7));
        other.split(p(7), Axis::Vertical, p(8));
        assert!(g.dock(p(2), other, DropZone::Right));
        assert_eq!(g.pane_count(), 6);
        assert_eq!(g.neighbor(p(2), Direction::Right), Some(p(7)));
        assert_eq!(g.neighbor(p(7), Direction::Down), Some(p(8)));
    }

    #[test]
    fn move_pane_between_trees() {
        let mut from = grid();
        let mut to = PaneNode::Leaf(p(5));
        let CloseResult::Remaining(_) = from.close(p(2)) else {
            panic!("grid keeps panes");
        };
        assert!(to.dock(p(5), PaneNode::Leaf(p(2)), DropZone::Left));
        assert_eq!(from.leaves(), vec![p(1), p(3), p(4)]);
        assert_eq!(to.leaves(), vec![p(2), p(5)]);
        // The last pane out leaves an empty tree.
        let mut lone = PaneNode::Leaf(p(5));
        assert_eq!(lone.close(p(5)), CloseResult::Empty);
    }

    #[test]
    fn swap_exchanges_places() {
        let mut g = grid();
        g.set_ratio(&[], 0.3);
        assert!(g.swap(p(1), p(4)));
        assert_eq!(g.leaves(), vec![p(4), p(3), p(2), p(1)]);
        assert_eq!(g.neighbor(p(4), Direction::Right), Some(p(2)));
        // Layout (ratios) stays.
        assert!(matches!(g, PaneNode::Split { ratio, .. } if ratio == 0.3));
        assert!(!g.swap(p(1), p(1)));
        assert!(!g.swap(p(1), p(99)));
    }

    #[test]
    fn drop_zone_hit_testing() {
        assert_eq!(drop_zone(0.05, 0.5), DropZone::Left);
        assert_eq!(drop_zone(0.95, 0.5), DropZone::Right);
        assert_eq!(drop_zone(0.5, 0.1), DropZone::Top);
        assert_eq!(drop_zone(0.5, 0.9), DropZone::Bottom);
        assert_eq!(drop_zone(0.5, 0.5), DropZone::Center);
        assert_eq!(drop_zone(0.3, 0.7), DropZone::Center);
        // Corners: the nearer side.
        assert_eq!(drop_zone(0.02, 0.1), DropZone::Left);
        assert_eq!(drop_zone(0.1, 0.02), DropZone::Top);
        // Just inside and just outside the band.
        assert_eq!(drop_zone(EDGE_BAND - 0.01, 0.5), DropZone::Left);
        assert_eq!(drop_zone(EDGE_BAND + 0.01, 0.5), DropZone::Center);
    }

    #[test]
    fn remap_keeps_layout() {
        let mut g = grid();
        g.set_ratio(&[], 0.3);
        let before = g.clone();
        g.remap(&mut |id| PaneId(id.0 + 10));
        assert_eq!(g.leaves(), vec![p(11), p(13), p(12), p(14)]);
        assert_eq!(g.neighbor(p(11), Direction::Right), Some(p(12)));
        g.remap(&mut |id| PaneId(id.0 - 10));
        assert_eq!(g, before);
    }
}
