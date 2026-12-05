//! Platform-independent two-phase layout engine (`Measure` -> `Arrange`).
//!
//! Every dialog is described declaratively; this module turns the declaration
//! Into physical-pixel rectangles. No caller ever hardcodes a coordinate.
//!
//! Primitives:
//! * `Control` - one leaf control with a preferred DIP size.
//! * `VStack` - vertical flow, children keep their measured height.
//! * `HStack` - horizontal flow.
//! * `TwoColumn` - two independent vertical flows; row heights never couple.
//! * `GroupBox` - titled frame with padding around a child layout.
//! * `Scrollable`- fixed-height viewport with its own vertical scroll offset.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SizeI32 {
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI32 {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn intersect(self, other: RectI32) -> Option<RectI32> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > x && bottom > y).then(|| RectI32::new(x, y, right - x, bottom - y))
    }
}

pub fn scale_dip(dip: i32, dpi: u32) -> i32 {
    ((dip as f64) * (dpi as f64 / 96.0)).round() as i32
}

/// Conservative text width estimate in DIP for the message font (9pt UI).
/// Used only to size preferred widths; the Win32 layer measures real extents.
pub fn estimate_text_width_dip(text: &str) -> i32 {
    let chars = text.chars().count() as i32;
    // Conservative: real GDI extents stay below this for the message font.
    (chars * 8 + 8).max(24)
}

#[derive(Debug, Clone)]
pub enum LayoutNode {
    Control {
        id: u16,
        pref_w: i32,
        pref_h: i32,
        expand_x: bool,
    },
    VStack {
        spacing: i32,
        children: Vec<LayoutNode>,
    },
    HStack {
        spacing: i32,
        children: Vec<LayoutNode>,
    },
    TwoColumn {
        col_spacing: i32,
        row_spacing: i32,
        left: Vec<LayoutNode>,
        right: Vec<LayoutNode>,
    },
    GroupBox {
        id: u16,
        padding: i32,
        header_h: i32,
        child: Box<LayoutNode>,
    },
    Scrollable {
        id: u16,
        viewport_h: i32,
        spacing: i32,
        /// Gutter reserved for the vertical scrollbar when the pane scrolls.
        scrollbar_w: i32,
        child: Box<LayoutNode>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacedControl {
    pub id: u16,
    pub rect: RectI32,
    pub is_group: bool,
}

/// One scrollable viewport produced by the layout pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollRegion {
    pub id: u16,
    /// Viewport rectangle (in the same coordinate space as placed controls).
    pub viewport: RectI32,
    /// Height of the scrollable content (>= `viewport.h` when scrolling is needed).
    pub content_h: i32,
    pub content_w: i32,
}

impl ScrollRegion {
    pub fn max_scroll(self) -> i32 {
        (self.content_h - self.viewport.h).max(0)
    }

    pub fn needs_scroll(self) -> bool {
        self.content_h > self.viewport.h
    }

    /// Clamps an arbitrary scroll offset into the legal range.
    pub fn clamp_offset(self, offset: i32) -> i32 {
        offset.clamp(0, self.max_scroll())
    }

    /// Scroll offset required to bring `rect` (content coordinates) into view.
    pub fn offset_to_reveal(self, rect: RectI32, current: i32) -> i32 {
        let top = rect.y;
        let bottom = rect.bottom();
        let current = self.clamp_offset(current);
        if top < current {
            top
        } else if bottom > current + self.viewport.h {
            bottom - self.viewport.h
        } else {
            current
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LayoutResult {
    pub placed: Vec<PlacedControl>,
    pub content_size: SizeI32,
    pub scroll_regions: Vec<ScrollRegion>,
}

impl LayoutResult {
    pub fn rect(&self, id: u16) -> Option<RectI32> {
        self.placed.iter().find(|p| p.id == id).map(|p| p.rect)
    }

    pub fn scroll_region(&self, id: u16) -> Option<ScrollRegion> {
        self.scroll_regions.iter().find(|r| r.id == id).copied()
    }

    /// Controls with a non-positive extent or that leave `container`.
    pub fn clipped(&self, container: RectI32) -> Vec<(u16, RectI32)> {
        self.placed
            .iter()
            .filter(|p| {
                p.rect.w <= 0
                    || p.rect.h <= 0
                    || p.rect.x < container.x
                    || p.rect.y < container.y
                    || p.rect.right() > container.right()
                    || p.rect.bottom() > container.bottom()
            })
            .map(|p| (p.id, p.rect))
            .collect()
    }

    /// Unintended overlaps between sibling controls. Group frames legitimately
    /// contain their children, so they are excluded from the comparison.
    pub fn overlapping_pairs(&self) -> Vec<(u16, u16)> {
        let items: Vec<&PlacedControl> = self.placed.iter().filter(|p| !p.is_group).collect();
        let mut pairs = Vec::new();
        for (i, a) in items.iter().enumerate() {
            for b in items.iter().skip(i + 1) {
                if a.rect.intersect(b.rect)
                    .is_some_and(|hit| hit.w > 1 && hit.h > 1)
                {
                    pairs.push((a.id, b.id));
                }
            }
        }
        pairs
    }

    /// True when every placed control is inside `container` with a positive size.
    pub fn fits(&self, container: RectI32) -> bool {
        self.clipped(container).is_empty()
    }
}

impl LayoutNode {
    pub fn measure(&self, max_w: i32) -> SizeI32 {
        match self {
            LayoutNode::Control {
                pref_w,
                pref_h,
                expand_x,
                ..
            } => SizeI32 {
                w: if *expand_x {
                    max_w.max(1)
                } else {
                    (*pref_w).min(max_w.max(1))
                },
                h: *pref_h,
            },
            LayoutNode::VStack { spacing, children } => {
                let mut total_h = 0;
                let mut max_child_w = 0;
                for (i, child) in children.iter().enumerate() {
                    let size = child.measure(max_w);
                    if i > 0 {
                        total_h += *spacing;
                    }
                    total_h += size.h;
                    max_child_w = max_child_w.max(size.w);
                }
                SizeI32 {
                    w: max_child_w,
                    h: total_h,
                }
            }
            LayoutNode::HStack { spacing, children } => {
                let mut total_w = 0;
                let mut max_h = 0;
                let mut remaining = max_w.max(1);
                for (i, child) in children.iter().enumerate() {
                    if i > 0 {
                        total_w += *spacing;
                        remaining = (remaining - *spacing).max(1);
                    }
                    let size = child.measure(remaining.max(1));
                    total_w += size.w;
                    remaining = (remaining - size.w).max(1);
                    max_h = max_h.max(size.h);
                }
                SizeI32 {
                    w: total_w.min(max_w.max(1)).max(1),
                    h: max_h,
                }
            }
            LayoutNode::TwoColumn {
                col_spacing,
                row_spacing,
                left,
                right,
            } => {
                let col_w = ((max_w - *col_spacing) / 2).max(80);
                let left_size = LayoutNode::VStack {
                    spacing: *row_spacing,
                    children: left.clone(),
                }
                .measure(col_w);
                let right_size = LayoutNode::VStack {
                    spacing: *row_spacing,
                    children: right.clone(),
                }
                .measure(col_w);
                SizeI32 {
                    w: left_size.w + *col_spacing + right_size.w,
                    h: left_size.h.max(right_size.h),
                }
            }
            LayoutNode::GroupBox {
                padding,
                header_h,
                child,
                ..
            } => {
                let inner_max = (max_w - padding * 2).max(40);
                let child_size = child.measure(inner_max);
                SizeI32 {
                    w: child_size.w + padding * 2,
                    h: header_h + child_size.h + padding * 2,
                }
            }
            LayoutNode::Scrollable {
                viewport_h,
                scrollbar_w,
                child,
                ..
            } => SizeI32 {
                w: child.measure((max_w - scrollbar_w).max(40)).w + *scrollbar_w,
                h: *viewport_h,
            },
        }
    }

    pub fn arrange(&self, bounds: RectI32, out: &mut Vec<PlacedControl>) {
        let mut scroll = Vec::new();
        self.arrange_with_scroll(bounds, out, &mut scroll);
    }

    fn arrange_with_scroll(
        &self,
        bounds: RectI32,
        out: &mut Vec<PlacedControl>,
        scroll: &mut Vec<ScrollRegion>,
    ) {
        match self {
            LayoutNode::Control {
                id,
                pref_w,
                pref_h,
                expand_x,
            } => {
                let w = if *expand_x {
                    bounds.w
                } else {
                    (*pref_w).min(bounds.w)
                };
                out.push(PlacedControl {
                    id: *id,
                    rect: RectI32 {
                        x: bounds.x,
                        y: bounds.y,
                        w: w.max(1),
                        h: (*pref_h).max(1),
                    },
                    is_group: false,
                });
            }
            LayoutNode::VStack { spacing, children } => {
                let mut y = bounds.y;
                for child in children {
                    let size = child.measure(bounds.w);
                    child.arrange_with_scroll(
                        RectI32 {
                            x: bounds.x,
                            y,
                            w: bounds.w,
                            h: size.h,
                        },
                        out,
                        scroll,
                    );
                    y += size.h + *spacing;
                }
            }
            LayoutNode::HStack { spacing, children } => {
                let mut x = bounds.x;
                for child in children {
                    let size = child.measure(bounds.w);
                    let w = size.w.min((bounds.right() - x).max(1));
                    child.arrange_with_scroll(
                        RectI32 {
                            x,
                            y: bounds.y,
                            w,
                            h: bounds.h.max(size.h),
                        },
                        out,
                        scroll,
                    );
                    x += w + *spacing;
                }
            }
            LayoutNode::TwoColumn {
                col_spacing,
                row_spacing,
                left,
                right,
            } => {
                let col_w = ((bounds.w - *col_spacing) / 2).max(80);
                let left_node = LayoutNode::VStack {
                    spacing: *row_spacing,
                    children: left.clone(),
                };
                let right_node = LayoutNode::VStack {
                    spacing: *row_spacing,
                    children: right.clone(),
                };
                left_node.arrange_with_scroll(
                    RectI32 {
                        x: bounds.x,
                        y: bounds.y,
                        w: col_w,
                        h: bounds.h,
                    },
                    out,
                    scroll,
                );
                right_node.arrange_with_scroll(
                    RectI32 {
                        x: bounds.x + col_w + *col_spacing,
                        y: bounds.y,
                        w: col_w,
                        h: bounds.h,
                    },
                    out,
                    scroll,
                );
            }
            LayoutNode::GroupBox {
                id,
                padding,
                header_h,
                child,
            } => {
                let measured = self.measure(bounds.w);
                let box_rect = RectI32 {
                    x: bounds.x,
                    y: bounds.y,
                    w: bounds.w,
                    h: measured.h.max(bounds.h),
                };
                out.push(PlacedControl {
                    id: *id,
                    rect: box_rect,
                    is_group: true,
                });
                let inner = RectI32 {
                    x: box_rect.x + *padding,
                    y: box_rect.y + *header_h + *padding,
                    w: (box_rect.w - padding * 2).max(20),
                    h: (box_rect.h - *header_h - padding * 2).max(10),
                };
                child.arrange_with_scroll(inner, out, scroll);
            }
            LayoutNode::Scrollable {
                id,
                viewport_h,
                spacing,
                scrollbar_w,
                child,
            } => {
                let viewport = RectI32 {
                    x: bounds.x,
                    y: bounds.y,
                    w: bounds.w,
                    h: (*viewport_h).max(1),
                };
                let inner_w = (viewport.w - *scrollbar_w).max(40);
                let content = child.measure(inner_w);
                out.push(PlacedControl {
                    id: *id,
                    rect: viewport,
                    // Containers (like GroupBox frames) are excluded from
                    // sibling-overlap checks.
                    is_group: true,
                });
                let content_h = content.h.max(viewport.h);
                child.arrange_with_scroll(
                    RectI32 {
                        x: viewport.x,
                        y: viewport.y,
                        w: inner_w,
                        h: content_h,
                    },
                    out,
                    scroll,
                );
                scroll.push(ScrollRegion {
                    id: *id,
                    viewport,
                    content_h,
                    content_w: content.w,
                });
                let _ = spacing;
            }
        }
    }
}

/// Measures and arranges `root` inside a container of `avail_w`.
pub fn compute_layout(root: &LayoutNode, origin_x: i32, origin_y: i32, avail_w: i32) -> LayoutResult {
    let content_size = root.measure(avail_w);
    let container = RectI32 {
        x: origin_x,
        y: origin_y,
        w: avail_w.max(content_size.w),
        h: content_size.h,
    };
    let mut placed = Vec::new();
    let mut scroll_regions = Vec::new();
    root.arrange_with_scroll(container, &mut placed, &mut scroll_regions);
    LayoutResult {
        placed,
        content_size,
        scroll_regions,
    }
}

/// Translates `rect` by `-offset_y` inside a scroll viewport.
pub fn scrolled(rect: RectI32, offset_y: i32) -> RectI32 {
    RectI32 {
        x: rect.x,
        y: rect.y - offset_y,
        w: rect.w,
        h: rect.h,
    }
}
