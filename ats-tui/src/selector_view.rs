use ratatui::layout::Rect;

/// Returns the 90% area centred in `area`; the rect never leaves `area`.
#[allow(dead_code)]
pub fn centred_area(area: Rect) -> Rect {
    let width = area.width.saturating_mul(90) / 100;
    let height = area.height.saturating_mul(90) / 100;
    let x = area.x.saturating_add(area.width.saturating_sub(width) / 2);
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_area_is_centred_ninety_percent() {
        assert_eq!(
            centred_area(Rect::new(0, 0, 100, 50)),
            Rect::new(5, 2, 90, 45)
        );
    }

    #[test]
    fn centred_area_offsets_with_parent_origin() {
        assert_eq!(
            centred_area(Rect::new(10, 4, 100, 50)),
            Rect::new(15, 6, 90, 45)
        );
    }

    #[test]
    fn centred_area_tiny_and_extreme_rects_stay_inside() {
        assert!(centred_area(Rect::new(0, 0, 1, 1)).width <= 1);
        let max = Rect::new(u16::MAX - 10, u16::MAX - 10, 10, 10);
        let inner = centred_area(max);
        assert!(inner.x >= max.x && inner.y >= max.y);
        let _ = centred_area(Rect::new(u16::MAX, u16::MAX, u16::MAX, u16::MAX));
    }
}
