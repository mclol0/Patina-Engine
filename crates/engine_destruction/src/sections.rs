//! Cutting a loose island into sections a solver body can hold.
//!
//! A solver caps the parts in one body (64 in 3D, 256 in 2D). An island larger than that
//! comes loose as several touching sections instead of being refused: the island is cut in
//! half along the axis its pieces spread furthest, again and again, until every section fits.
//! Sections are slabs of neighbouring pieces, and the cut depends only on piece centres and
//! IDs, so it is the same on every target.
use crate::PieceId;

/// Cut `island` into sections of at most `max_parts` pieces (at least 1). `centre` gives a
/// piece's centre, metres. Each section's pieces are sorted by ID; sections are ordered by
/// their first piece. An island that fits is one section.
#[must_use]
pub fn split_island(
    island: &[PieceId],
    max_parts: u32,
    centre: impl Fn(PieceId) -> [f64; 3],
) -> Vec<Vec<PieceId>> {
    let max = usize::try_from(max_parts.max(1)).unwrap_or(usize::MAX);
    let mut items: Vec<(PieceId, [f64; 3])> = island.iter().map(|p| (*p, centre(*p))).collect();
    items.sort_by_key(|(p, _)| *p);
    items.dedup_by_key(|(p, _)| *p);
    let mut out = Vec::new();
    cut(&mut items, max, &mut out);
    for section in &mut out {
        section.sort_unstable();
    }
    out.sort_by_key(|s| s.first().copied());
    out
}

fn cut(items: &mut [(PieceId, [f64; 3])], max: usize, out: &mut Vec<Vec<PieceId>>) {
    if items.len() <= max {
        if !items.is_empty() {
            out.push(items.iter().map(|(p, _)| *p).collect());
        }
        return;
    }
    // The axis the centres spread furthest along; ties go to the lower axis.
    let mut axis = 0;
    let mut widest = f64::NEG_INFINITY;
    for a in 0..3 {
        let (lo, hi) = items
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), i| {
                (lo.min(i.1[a]), hi.max(i.1[a]))
            });
        if hi - lo > widest {
            widest = hi - lo;
            axis = a;
        }
    }
    items.sort_by(|x, y| x.1[axis].total_cmp(&y.1[axis]).then(x.0.cmp(&y.0)));
    let (low, high) = items.split_at_mut(items.len() / 2);
    cut(low, max, out);
    cut(high, max, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_island_that_fits_is_one_section_and_a_big_one_is_cut_into_slabs() {
        let ids: Vec<PieceId> = (1..=10).map(PieceId).collect();
        let col = |p: PieceId| [0.0, f64::from(p.0), 0.0];
        assert_eq!(split_island(&ids, 10, col), vec![ids.clone()]);
        // A column of 10 in sections of at most 3: cut along y into neighbours.
        let s = split_island(&ids, 3, col);
        assert!(s.iter().all(|s| (1..=3).contains(&s.len())), "{s:?}");
        assert_eq!(s.concat().len(), 10);
        for section in &s {
            assert!(section.windows(2).all(|w| w[1].0 == w[0].0 + 1), "{s:?}");
        }
        // A 1,000-piece grid in sections of at most 64.
        let grid: Vec<PieceId> = (0..1000).map(PieceId).collect();
        let at = |p: PieceId| {
            [
                f64::from(p.0 % 10),
                f64::from(p.0 / 10 % 10),
                f64::from(p.0 / 100),
            ]
        };
        let s = split_island(&grid, 64, at);
        assert!(s.iter().all(|s| s.len() <= 64));
        let mut all = s.concat();
        all.sort_unstable();
        assert_eq!(all, grid);
        // Order and repeats in the input do not matter; a cap of 0 acts as 1.
        let mut shuffled: Vec<PieceId> = grid.iter().rev().copied().collect();
        shuffled.push(PieceId(5));
        assert_eq!(split_island(&shuffled, 64, at), s);
        assert_eq!(split_island(&ids[..2], 0, col).len(), 2);
    }
}
