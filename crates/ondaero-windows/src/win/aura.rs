// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    ID2D1DeviceContext5,
};
use windows::core::Result;
use windows_numerics::Vector2;

use super::paint;

/// How wide the line is, in CSS pixels.
const LINE: f64 = 2.0;

/// The island's body the line follows, in pixels: its sides from `top` (the screen's top, or a pill's), its bottom, and
/// the bottom corners' radius.
#[derive(Debug, Clone, Copy)]
pub struct Body {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub radius: f64,
}

impl Body {
    /// `outline` below the screen's top, or a pill's gap.
    pub fn of(outline: &crate::shape::Outline) -> Self {
        Self {
            left: outline.left,
            right: outline.right,
            top: outline.pill.map_or(0.0, |(gap, _)| gap),
            bottom: outline.bottom,
            radius: outline.radius,
        }
    }
}

/// One plain line just inside `body`'s edge, up both sides and along the bottom, in `ink`: something waits for an
/// answer, is done, listens, or takes the file being dragged.
pub fn draw(
    context: &ID2D1DeviceContext5,
    body: Body,
    ink: D2D1_COLOR_F,
    scale: f64,
) -> Result<()> {
    let line = LINE * scale;
    let (left, right) = (body.left + line / 2.0, body.right - line / 2.0);
    let (top, bottom) = (body.top, body.bottom - line / 2.0);
    if ink.a <= 0.0 || bottom <= top || right <= left {
        return Ok(());
    }
    let r = (body.radius - line / 2.0)
        .max(0.0)
        .min((right - left) / 2.0)
        .min(bottom - top);
    let point = |x: f64, y: f64| Vector2 {
        x: x as f32,
        y: y as f32,
    };
    let arc = |x: f64, y: f64| D2D1_ARC_SEGMENT {
        point: point(x, y),
        size: D2D_SIZE_F {
            width: r as f32,
            height: r as f32,
        },
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    };
    unsafe {
        let path = context.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(point(left, top), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLine(point(left, bottom - r));
        sink.AddArc(&arc(left + r, bottom));
        sink.AddLine(point(right - r, bottom));
        sink.AddArc(&arc(right, bottom - r));
        sink.AddLine(point(right, top));
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let brush = paint::solid(context, ink)?;
        context.DrawGeometry(&path, &brush, line as f32, None);
    }
    Ok(())
}
