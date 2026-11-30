//! Bar and ring quantisation to whole UI pixels (request #20).

/// Filled width in whole pixels of a bar `width` pixels long showing `value` of `max`.
///
/// The fill is `floor(value / max * width)`, except that any non-zero value shows at least
/// one pixel and any value below `max` leaves at least one pixel empty, so "almost empty" and
/// "almost full" stay readable. Non-finite or non-positive inputs give `0`.
pub fn bar_fill_pixels(value: f32, max: f32, width: u32) -> u32 {
    if width == 0 || !value.is_finite() || !max.is_finite() || max <= 0.0 || value <= 0.0 {
        return 0;
    }
    if value >= max {
        return width;
    }
    let px = ((f64::from(value) / f64::from(max)) * f64::from(width)).floor() as u32;
    px.clamp(1, width.saturating_sub(1).max(1))
}

/// Splits a bar `width` pixels long into `segments` segments separated by `gap` pixels.
/// Returns `(x, width)` per segment; the remainder pixels go to the first segments.
pub fn segment_spans(width: u32, segments: u32, gap: u32) -> Vec<(u32, u32)> {
    if segments == 0 {
        return Vec::new();
    }
    let gaps = gap * (segments - 1);
    let usable = width.saturating_sub(gaps);
    let base = usable / segments;
    let extra = usable % segments;
    let mut x = 0;
    (0..segments)
        .map(|i| {
            let w = base + u32::from(i < extra);
            let span = (x, w);
            x += w + gap;
            span
        })
        .collect()
}

/// Filled pixels per segment of a segmented bar: the fill is quantised over the total segment
/// pixels (gaps excluded) with [`bar_fill_pixels`] and poured into the segments in order.
/// Returns `(x, filled_width, segment_width)` per segment.
pub fn segmented_fill(
    value: f32,
    max: f32,
    width: u32,
    segments: u32,
    gap: u32,
) -> Vec<(u32, u32, u32)> {
    let spans = segment_spans(width, segments, gap);
    let total: u32 = spans.iter().map(|(_, w)| w).sum();
    let mut remaining = bar_fill_pixels(value, max, total);
    spans
        .into_iter()
        .map(|(x, w)| {
            let filled = remaining.min(w);
            remaining -= filled;
            (x, filled, w)
        })
        .collect()
}

/// Frame of a `frames`-frame ring or gauge sheet showing `value` of `max`: frame `0` is empty
/// and the last frame full, rounded to the nearest frame, with the same rule as
/// [`bar_fill_pixels`] (non-zero never shows empty, below max never shows full).
pub fn gauge_frame(value: f32, max: f32, frames: u32) -> u32 {
    if frames <= 1 || !value.is_finite() || !max.is_finite() || max <= 0.0 || value <= 0.0 {
        return 0;
    }
    let last = frames - 1;
    if value >= max {
        return last;
    }
    let frame = ((f64::from(value) / f64::from(max)) * f64::from(last)).round() as u32;
    frame.clamp(1, last.saturating_sub(1).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_is_quantised_to_whole_pixels_with_readable_ends() {
        assert_eq!(bar_fill_pixels(18.0, 22.0, 50), 40); // 40.9 -> 40
        assert_eq!(bar_fill_pixels(11.0, 22.0, 50), 25);
        assert_eq!(bar_fill_pixels(22.0, 22.0, 50), 50);
        assert_eq!(bar_fill_pixels(30.0, 22.0, 50), 50);
        assert_eq!(bar_fill_pixels(0.0, 22.0, 50), 0);
        assert_eq!(bar_fill_pixels(0.01, 22.0, 50), 1); // never invisible when non-zero
        assert_eq!(bar_fill_pixels(21.99, 22.0, 50), 49); // never full below max
        assert_eq!(bar_fill_pixels(f32::NAN, 22.0, 50), 0);
        assert_eq!(bar_fill_pixels(5.0, 0.0, 50), 0);
        assert_eq!(bar_fill_pixels(0.5, 1.0, 1), 1);
        // Every value maps to an integer that never decreases as the value grows.
        let mut last = 0;
        for i in 0..=1000 {
            let px = bar_fill_pixels(i as f32 / 10.0, 100.0, 37);
            assert!(px >= last);
            last = px;
        }
    }

    #[test]
    fn segments_split_width_and_fill_in_order() {
        // 50 px, 4 segments, 2 px gaps: 44 usable -> 11 each.
        assert_eq!(
            segment_spans(50, 4, 2),
            vec![(0, 11), (13, 11), (26, 11), (39, 11)]
        );
        // 10 usable over 3 -> 4, 3, 3.
        assert_eq!(segment_spans(12, 3, 1), vec![(0, 4), (5, 3), (9, 3)]);
        // Half of 44 px = 22: two full segments.
        let fill = segmented_fill(5.0, 10.0, 50, 4, 2);
        assert_eq!(
            fill.iter().map(|f| f.1).collect::<Vec<_>>(),
            vec![11, 11, 0, 0]
        );
        let fill = segmented_fill(6.0, 10.0, 50, 4, 2); // 26.4 -> 26
        assert_eq!(
            fill.iter().map(|f| f.1).collect::<Vec<_>>(),
            vec![11, 11, 4, 0]
        );
        assert!(segment_spans(10, 0, 1).is_empty());
    }

    #[test]
    fn gauge_frames_round_with_readable_ends() {
        assert_eq!(gauge_frame(0.0, 10.0, 13), 0);
        assert_eq!(gauge_frame(10.0, 10.0, 13), 12);
        assert_eq!(gauge_frame(5.0, 10.0, 13), 6);
        assert_eq!(gauge_frame(0.1, 10.0, 13), 1);
        assert_eq!(gauge_frame(9.9, 10.0, 13), 11);
        assert_eq!(gauge_frame(3.0, 10.0, 1), 0);
    }
}
