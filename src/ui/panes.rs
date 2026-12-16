//! The split layout of one tab: a binary tree whose leaves are panes and whose
//! inner nodes are dividers. Only ids and ratios live here, no views and no
//! GPUI state, so splitting, closing, docking and moving the focus can be
//! tested without a window. `tabs.rs` owns the views, draws the tree and maps
//! pane ids to them.

pub use gpui::Axis;

/// Identifies one pane across all tabs of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

/// A direction on screen, for moving the focus, swapping panes and moving
/// dividers with the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// Axis of the splits that lie in this direction: left and right cross
    /// vertical dividers between panes side by side, which is
    /// [`Axis::Horizontal`].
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

/// Smallest and largest share of a split that its first half can get. A pane
/// can therefore never be dragged or resized out of sight.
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

/// One node of the layout tree.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneNode {
    /// A pane.
    Leaf(PaneId),
    /// Two halves with a divider between them. `Horizontal` puts `a` left and
    /// `b` right, `Vertical` puts `a` on top and `b` below.
    Split {
        axis: Axis,
        /// Share of the space that `a` gets (0 to 1, see [`clamp_ratio`]).
        ratio: f32,
        a: Box<PaneNode>,
        b: Box<PaneNode>,
    },
}

/// What [`PaneNode::close`] leaves behind.
#[derive(Debug, Clone, PartialEq)]
pub enum CloseResult {
    /// The tree after removing the pane (the node itself is updated too).
    Remaining(PaneNode),
    /// The closed pane was the last one; the tab should close.
    Empty,
}

/// Place of a pane when the whole tab is a square of side 1. Only used to find
/// neighbours, so neither pixels nor the width of the dividers matter.
#[derive(Debug, Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    /// The whole tab.
    const UNIT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    fn right(&self) -> f32 {
        self.x + self.w
    }

    fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Cuts the rectangle in two; the first half gets the share `ratio`.
    fn split(self, axis: Axis, ratio: f32) -> (Rect, Rect) {
        match axis {
            Axis::Horizontal => {
                let w = self.w * ratio;
                (
                    Rect { w, ..self },
                    Rect {
                        x: self.x + w,
                        w: self.w * (1.0 - ratio),
                        ..self
                    },
                )
            }
            Axis::Vertical => {
                let h = self.h * ratio;
                (
                    Rect { h, ..self },
                    Rect {
                        y: self.y + h,
                        h: self.h * (1.0 - ratio),
                        ..self
                    },
                )
            }
        }
    }
}

/// Length that the ranges `a0..a1` and `b0..b1` have in common. Negative if
/// there is a gap between them.
fn overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}

/// Tolerance for comparing edges. The same edge is computed along different
/// branches of the tree, so the results can differ by rounding.
const EPS: f32 = 1e-4;

impl PaneNode {
    /// Whether pane `id` is somewhere in this tree.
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

    /// Docks `node` at `zone` of `target`. Returns false if `target` is not in
    /// this tree.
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

    /// Removes `target`; its sibling takes the freed space. A tree that is only
    /// `target` is left as it is and reported as [`CloseResult::Empty`].
    pub fn close(&mut self, target: PaneId) -> CloseResult {
        if *self == PaneNode::Leaf(target) {
            return CloseResult::Empty;
        }
        self.remove(target);
        CloseResult::Remaining(self.clone())
    }

    /// Replaces the split that has `target` as a direct child by the other
    /// child. Returns false if `target` is not in this tree or is all of it.
    fn remove(&mut self, target: PaneId) -> bool {
        let PaneNode::Split { a, b, .. } = self else {
            return false;
        };
        // The sibling has to move out of the box it lives in, and something has
        // to stay behind. The placeholder goes away with the old split below.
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

    /// Moves the nearest divider of the matching axis around `target` by
    /// `delta` (a share of that split, not of the tab). Left and Up make the
    /// first half smaller, Right and Down make it larger, no matter on which
    /// side `target` is. The ratio stays in [`MIN_RATIO`, `MAX_RATIO`]. Returns
    /// false if no such divider exists.
    pub fn resize(&mut self, target: PaneId, dir: Direction, delta: f32) -> bool {
        let PaneNode::Split { axis, ratio, a, b } = self else {
            return false;
        };
        if !a.contains(target) && !b.contains(target) {
            return false;
        }
        // The innermost split wins, so the children are asked first.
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

    /// Adds the rectangle of every pane below this node to `out`, in reading
    /// order. `rect` is the space this node itself gets.
    fn layout(&self, rect: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            PaneNode::Leaf(id) => out.push((*id, rect)),
            PaneNode::Split { axis, ratio, a, b } => {
                let (rect_a, rect_b) = rect.split(*axis, clamp_ratio(*ratio));
                a.layout(rect_a, out);
                b.layout(rect_b, out);
            }
        }
    }

    /// The pane that touches `from` on side `dir`, picking the one with the
    /// longest shared edge (first in reading order on a tie).
    pub fn neighbor(&self, from: PaneId, dir: Direction) -> Option<PaneId> {
        let mut rects = Vec::new();
        self.layout(Rect::UNIT, &mut rects);
        // `None` here means that `from` is not in this tree.
        let origin = rects.iter().find(|(id, _)| *id == from)?.1;
        let mut best: Option<(PaneId, f32)> = None;
        for (id, other) in &rects {
            if *id == from {
                continue;
            }
            // Distance between the edge of `origin` on side `dir` and the
            // opposite edge of the other pane: 0 when the two lie next to each
            // other.
            let gap = match dir {
                Direction::Left => other.right() - origin.x,
                Direction::Right => origin.right() - other.x,
                Direction::Up => other.bottom() - origin.y,
                Direction::Down => origin.bottom() - other.y,
            };
            let touches = gap.abs() < EPS;
            // Touching in a single corner is not enough, so the length of the
            // common edge counts.
            let shared = match dir.axis() {
                Axis::Horizontal => overlap(other.y, other.bottom(), origin.y, origin.bottom()),
                Axis::Vertical => overlap(other.x, other.right(), origin.x, origin.right()),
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
