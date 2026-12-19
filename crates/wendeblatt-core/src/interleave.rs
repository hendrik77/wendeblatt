//! Duplex interleaving and mismatch alignment (spec section 5).
//!
//! Notation follows the specification: `n_front` is $N_F$, `n_back` is $N_B$,
//! sheets are numbered `1..=T` with $T = \max(N_F, N_B)$. Page indices in
//! [`PageRef`] are 0-based positions in arrival order (`F_1` is index 0).
//!
//! [`interleave`] is a total function over valid alignments: **no page is ever
//! dropped or duplicated by it**. Dropping a blank trailing back is a separate,
//! explicit step (see `session::Manifest::layout`).

use crate::error::{Error, Result};

/// Which side of a sheet a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    /// A page of pass 1 (front side).
    Front,
    /// A page of pass 2 (back side).
    Back,
}

/// A reference to an input page: its side and its 0-based arrival index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageRef {
    /// Front (pass 1) or back (pass 2).
    pub side: Side,
    /// 0-based index in arrival order within its pass.
    pub index: usize,
}

/// One output page of the interleaving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    /// The input page.
    pub page: PageRef,
    /// The 1-based sheet number in the alignment (`1..=T`).
    pub sheet: u32,
    /// Whether the page gets an automatic 180 degree `/Rotate` (`rotate_back_180`,
    /// applied to every back page after assignment, spec 5.5).
    pub rotate_180: bool,
    /// Whether the sheet has both a front and a back in the alignment. Surplus
    /// backs (set $P$) and fronts without back (set $M$) are not paired.
    pub paired: bool,
}

/// The alignment of fronts and backs when the counts differ (spec 5.3).
///
/// Sheet numbers are 1-based and sorted ascending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alignment {
    /// $N_F = N_B$: every sheet has both sides.
    Equal,
    /// $N_B < N_F$: the set $M$ of sheets **without a back**, $|M| = N_F - N_B$.
    MissingBack(Vec<u32>),
    /// $N_B > N_F$: the set $P$ of sheets **without a front**, $|P| = N_B - N_F$.
    UnpairedBack(Vec<u32>),
}

impl Alignment {
    /// The default alignment of decision 6: the **last** sheets lack the missing
    /// pages. For $N_B = 0$ this is $M = \{1..N_F\}$ (simplex).
    pub fn default_for(n_front: usize, n_back: usize) -> Alignment {
        match n_front.cmp(&n_back) {
            std::cmp::Ordering::Equal => Alignment::Equal,
            std::cmp::Ordering::Greater => {
                Alignment::MissingBack(((n_back + 1)..=n_front).map(sheet_no).collect())
            }
            std::cmp::Ordering::Less => {
                Alignment::UnpairedBack(((n_front + 1)..=n_back).map(sheet_no).collect())
            }
        }
    }

    /// The alignment for a document with no back pass: $M = \{1..N_F\}$.
    pub fn no_back(n_front: usize) -> Alignment {
        if n_front == 0 {
            Alignment::Equal
        } else {
            Alignment::MissingBack((1..=n_front).map(sheet_no).collect())
        }
    }

    /// Builds an alignment from a user-given set of sheet numbers, sorting it.
    /// `missing_back` is `true` for `--missing-back` ($M$) and `false` for
    /// `--unpaired-back` ($P$). Call [`Alignment::validate`] afterwards.
    pub fn from_user_set(missing_back: bool, mut sheets: Vec<u32>) -> Alignment {
        sheets.sort_unstable();
        if missing_back {
            Alignment::MissingBack(sheets)
        } else {
            Alignment::UnpairedBack(sheets)
        }
    }

    /// Checks the alignment against the page counts.
    ///
    /// # Errors
    /// [`Error::PageMismatch`] if `Equal` is used with unequal counts, and
    /// [`Error::Usage`] if a set has the wrong size, a duplicate, or a sheet outside
    /// `1..=T`, or names the wrong kind (M with more backs than fronts).
    pub fn validate(&self, n_front: usize, n_back: usize) -> Result<()> {
        let t = n_front.max(n_back);
        let (set, expected, kind) = match self {
            Alignment::Equal => {
                return if n_front == n_back {
                    Ok(())
                } else {
                    Err(Error::PageMismatch { n_front, n_back })
                };
            }
            Alignment::MissingBack(s) => {
                if n_back >= n_front {
                    return Err(Error::Usage(format!(
                        "--missing-back needs fewer back pages than front pages ({n_front} fronts, {n_back} backs)"
                    )));
                }
                (s, n_front - n_back, "missing-back")
            }
            Alignment::UnpairedBack(s) => {
                if n_back <= n_front {
                    return Err(Error::Usage(format!(
                        "--unpaired-back needs more back pages than front pages ({n_front} fronts, {n_back} backs)"
                    )));
                }
                (s, n_back - n_front, "unpaired-back")
            }
        };
        if set.len() != expected {
            return Err(Error::Usage(format!(
                "{kind} needs exactly {expected} sheet number(s), got {}",
                set.len()
            )));
        }
        for w in set.windows(2) {
            if w[0] >= w[1] {
                return Err(Error::Usage(format!(
                    "{kind}: sheet numbers must be distinct"
                )));
            }
        }
        if let Some(&bad) = set.iter().find(|&&s| s == 0 || s as usize > t) {
            return Err(Error::Usage(format!(
                "{kind}: sheet {bad} is outside 1..={t}"
            )));
        }
        Ok(())
    }

    /// The sorted sheet numbers of $M$ (empty unless `MissingBack`).
    pub fn missing_back(&self) -> &[u32] {
        match self {
            Alignment::MissingBack(s) => s,
            _ => &[],
        }
    }

    /// The sorted sheet numbers of $P$ (empty unless `UnpairedBack`).
    pub fn unpaired_back(&self) -> &[u32] {
        match self {
            Alignment::UnpairedBack(s) => s,
            _ => &[],
        }
    }
}

fn sheet_no(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Computes the output order $D$ (spec 5.2, 5.3, 5.5).
///
/// * `reverse`: the stack was flipped as a whole, so back page $B_j$ belongs to
///   sheet $s_{N_B+1-j}$; with `reverse` off, to $s_j$.
/// * `rotate_back_180`: every back page gets `rotate_180 = true` (applied after
///   the assignment).
///
/// # Errors
/// See [`Alignment::validate`].
pub fn interleave(
    n_front: usize,
    n_back: usize,
    reverse: bool,
    rotate_back_180: bool,
    alignment: &Alignment,
) -> Result<Vec<Slot>> {
    alignment.validate(n_front, n_back)?;
    let t = n_front.max(n_back);

    // has_front[s], has_back[s] for sheets 1..=t (index 0 unused).
    let mut has_front = vec![true; t + 1];
    let mut has_back = vec![true; t + 1];
    for &s in alignment.unpaired_back() {
        has_front[s as usize] = false;
    }
    for &s in alignment.missing_back() {
        has_back[s as usize] = false;
    }

    // Fronts in ascending order to the sheets that have one.
    let mut front_of = vec![None; t + 1];
    let mut next_front = 0usize;
    for s in 1..=t {
        if has_front[s] {
            front_of[s] = Some(next_front);
            next_front += 1;
        }
    }
    // Backs: S = sheets that have a back, ascending. B_j -> s_{N_B+1-j} (reverse)
    // or s_j; with 0-based back index b: S[n_b-1-b] (reverse) or S[b].
    let sheets_with_back: Vec<usize> = (1..=t).filter(|&s| has_back[s]).collect();
    debug_assert_eq!(sheets_with_back.len(), n_back);
    let mut back_of = vec![None; t + 1];
    for (pos, &s) in sheets_with_back.iter().enumerate() {
        back_of[s] = Some(if reverse { n_back - 1 - pos } else { pos });
    }

    let mut out = Vec::with_capacity(n_front + n_back);
    for s in 1..=t {
        let paired = has_front[s] && has_back[s];
        let sheet = sheet_no(s);
        if let Some(index) = front_of[s] {
            out.push(Slot {
                page: PageRef {
                    side: Side::Front,
                    index,
                },
                sheet,
                rotate_180: false,
                paired,
            });
        }
        if let Some(index) = back_of[s] {
            out.push(Slot {
                page: PageRef {
                    side: Side::Back,
                    index,
                },
                sheet,
                rotate_180: rotate_back_180,
                paired,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Renders the order as `F1 B5 F2 ...` (1-based like the specification).
    fn render(slots: &[Slot]) -> String {
        slots
            .iter()
            .map(|s| {
                let c = if s.page.side == Side::Front { 'F' } else { 'B' };
                format!("{c}{}", s.page.index + 1)
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn run(nf: usize, nb: usize, reverse: bool, al: &Alignment) -> String {
        render(&interleave(nf, nb, reverse, false, al).unwrap())
    }

    /// AC-1: five sheets, fronts 1,3,5,7,9; backs arrive 10,8,6,4,2.
    #[test]
    fn ac1_five_sheets_reverse_on_gives_pages_1_to_10() {
        let fronts = [1, 3, 5, 7, 9];
        let backs = [10, 8, 6, 4, 2];
        let slots = interleave(5, 5, true, false, &Alignment::Equal).unwrap();
        let content: Vec<i32> = slots
            .iter()
            .map(|s| match s.page.side {
                Side::Front => fronts[s.page.index],
                Side::Back => backs[s.page.index],
            })
            .collect();
        assert_eq!(content, (1..=10).collect::<Vec<_>>());
        assert!(slots.iter().all(|s| s.paired));
    }

    /// AC-2: 5 fronts, 4 backs, default alignment M={5}.
    #[test]
    fn ac2_five_fronts_four_backs_default() {
        let al = Alignment::default_for(5, 4);
        assert_eq!(al, Alignment::MissingBack(vec![5]));
        assert_eq!(run(5, 4, true, &al), "F1 B4 F2 B3 F3 B2 F4 B1 F5");
        let slots = interleave(5, 4, true, false, &al).unwrap();
        // B1 is the back of sheet 4; F5 is unpaired.
        let b1 = slots
            .iter()
            .find(|s| {
                s.page
                    == PageRef {
                        side: Side::Back,
                        index: 0,
                    }
            })
            .unwrap();
        assert_eq!(b1.sheet, 4);
        assert!(!slots.last().unwrap().paired);
    }

    /// AC-15: 5 fronts, 4 backs, user M={2}.
    #[test]
    fn ac15_user_missing_back_two() {
        let al = Alignment::MissingBack(vec![2]);
        assert_eq!(run(5, 4, true, &al), "F1 B4 F2 F3 B3 F4 B2 F5 B1");
    }

    /// AC-16: 3 fronts, 4 backs, default P={4}; surplus back present and unpaired.
    #[test]
    fn ac16_three_fronts_four_backs_default() {
        let al = Alignment::default_for(3, 4);
        assert_eq!(al, Alignment::UnpairedBack(vec![4]));
        let slots = interleave(3, 4, true, false, &al).unwrap();
        assert_eq!(render(&slots), "F1 B4 F2 B3 F3 B2 B1");
        let last = slots.last().unwrap();
        assert_eq!(
            last.page,
            PageRef {
                side: Side::Back,
                index: 0
            }
        );
        assert!(!last.paired);
        assert_eq!(slots.len(), 7);
    }

    /// AC-18 (order and rotation part): reverse off, rotate_back_180 on.
    #[test]
    fn ac18_reverse_off_with_rotation() {
        let slots = interleave(3, 3, false, true, &Alignment::Equal).unwrap();
        assert_eq!(render(&slots), "F1 B1 F2 B2 F3 B3");
        for s in &slots {
            assert_eq!(s.rotate_180, s.page.side == Side::Back);
        }
    }

    #[test]
    fn reverse_off_with_five_and_four() {
        let al = Alignment::default_for(5, 4);
        assert_eq!(run(5, 4, false, &al), "F1 B1 F2 B2 F3 B3 F4 B4 F5");
    }

    #[test]
    fn single_sheet() {
        assert_eq!(run(1, 1, true, &Alignment::Equal), "F1 B1");
        assert_eq!(run(1, 1, false, &Alignment::Equal), "F1 B1");
    }

    /// N_B = 0: simplex, D = F, via the default and via the explicit no-back set.
    #[test]
    fn no_back_pass_gives_fronts_only() {
        let al = Alignment::default_for(3, 0);
        assert_eq!(al, Alignment::no_back(3));
        assert_eq!(run(3, 0, true, &al), "F1 F2 F3");
        assert_eq!(run(3, 0, false, &al), "F1 F2 F3");
        assert!(
            interleave(3, 0, true, true, &al)
                .unwrap()
                .iter()
                .all(|s| !s.rotate_180)
        );
    }

    #[test]
    fn empty_input() {
        assert!(
            interleave(0, 0, true, false, &Alignment::Equal)
                .unwrap()
                .is_empty()
        );
        // N_F = 0, N_B > 0 is total too (all backs are surplus).
        let al = Alignment::default_for(0, 2);
        assert_eq!(run(0, 2, true, &al), "B2 B1");
    }

    #[test]
    fn equal_with_unequal_counts_is_a_page_mismatch() {
        let err = interleave(5, 4, true, false, &Alignment::Equal).unwrap_err();
        assert!(matches!(
            err,
            Error::PageMismatch {
                n_front: 5,
                n_back: 4
            }
        ));
    }

    #[test]
    fn invalid_sets_are_rejected() {
        let bad = [
            Alignment::MissingBack(vec![]),
            Alignment::MissingBack(vec![6]),
            Alignment::MissingBack(vec![0]),
            Alignment::MissingBack(vec![2, 3]),
            Alignment::UnpairedBack(vec![1]),
        ];
        for al in bad {
            assert!(al.validate(5, 4).is_err(), "{al:?}");
        }
        assert!(Alignment::MissingBack(vec![2, 2]).validate(6, 4).is_err());
        assert!(Alignment::UnpairedBack(vec![5]).validate(3, 4).is_err());
        assert!(Alignment::MissingBack(vec![1]).validate(4, 5).is_err());
    }

    fn arb_case() -> impl Strategy<Value = (usize, usize, bool, Alignment)> {
        (0usize..30, 0usize..30, any::<bool>()).prop_flat_map(|(nf, nb, rev)| {
            let t = nf.max(nb);
            let k = nf.abs_diff(nb);
            let universe: Vec<u32> = (1..=t).map(sheet_no).collect();
            proptest::sample::subsequence(universe, k).prop_map(move |set| {
                let al = match nf.cmp(&nb) {
                    std::cmp::Ordering::Equal => Alignment::Equal,
                    std::cmp::Ordering::Greater => Alignment::MissingBack(set),
                    std::cmp::Ordering::Less => Alignment::UnpairedBack(set),
                };
                (nf, nb, rev, al)
            })
        })
    }

    proptest! {
        /// Every input page appears exactly once; nothing else appears.
        #[test]
        fn every_page_exactly_once((nf, nb, rev, al) in arb_case(), rot in any::<bool>()) {
            let slots = interleave(nf, nb, rev, rot, &al).unwrap();
            prop_assert_eq!(slots.len(), nf + nb);
            let mut seen = std::collections::HashSet::new();
            for s in &slots {
                prop_assert!(seen.insert(s.page), "duplicate {:?}", s.page);
                let limit = if s.page.side == Side::Front { nf } else { nb };
                prop_assert!(s.page.index < limit);
            }
        }

        /// Fronts keep their order; backs are descending with reverse, ascending without.
        #[test]
        fn order_invariants((nf, nb, rev, al) in arb_case()) {
            let slots = interleave(nf, nb, rev, false, &al).unwrap();
            let fronts: Vec<usize> = slots.iter().filter(|s| s.page.side == Side::Front).map(|s| s.page.index).collect();
            let backs: Vec<usize> = slots.iter().filter(|s| s.page.side == Side::Back).map(|s| s.page.index).collect();
            prop_assert!(fronts.windows(2).all(|w| w[0] < w[1]));
            if rev {
                prop_assert!(backs.windows(2).all(|w| w[0] > w[1]));
            } else {
                prop_assert!(backs.windows(2).all(|w| w[0] < w[1]));
            }
        }

        /// Sheets never go backwards, hold at most a front then a back, and
        /// `paired` is true exactly for sheets with two pages.
        #[test]
        fn sheet_structure((nf, nb, rev, al) in arb_case()) {
            let slots = interleave(nf, nb, rev, false, &al).unwrap();
            prop_assert!(slots.windows(2).all(|w| w[0].sheet <= w[1].sheet));
            let mut per_sheet = std::collections::BTreeMap::<u32, Vec<&Slot>>::new();
            for s in &slots { per_sheet.entry(s.sheet).or_default().push(s); }
            for group in per_sheet.values() {
                prop_assert!(group.len() <= 2);
                if group.len() == 2 {
                    prop_assert_eq!(group[0].page.side, Side::Front);
                    prop_assert_eq!(group[1].page.side, Side::Back);
                }
                for s in group { prop_assert_eq!(s.paired, group.len() == 2); }
            }
        }

        /// With N_F = N_B, reversing the back sequence under `reverse` on equals `reverse` off.
        #[test]
        fn reverse_on_equals_reversed_backs_off(n in 0usize..40) {
            let on = interleave(n, n, true, false, &Alignment::Equal).unwrap();
            let off = interleave(n, n, false, false, &Alignment::Equal).unwrap();
            let mapped: Vec<PageRef> = on.iter().map(|s| match s.page.side {
                Side::Front => s.page,
                Side::Back => PageRef { side: Side::Back, index: n - 1 - s.page.index },
            }).collect();
            let off_refs: Vec<PageRef> = off.iter().map(|s| s.page).collect();
            prop_assert_eq!(mapped, off_refs);
        }

        /// The default alignment is always valid and keeps the last sheets unpaired.
        #[test]
        fn default_alignment_is_valid(nf in 0usize..40, nb in 0usize..40, rev in any::<bool>()) {
            let al = Alignment::default_for(nf, nb);
            prop_assert!(al.validate(nf, nb).is_ok());
            let slots = interleave(nf, nb, rev, false, &al).unwrap();
            prop_assert_eq!(slots.len(), nf + nb);
            let paired = slots.iter().filter(|s| s.paired).count();
            prop_assert_eq!(paired, 2 * nf.min(nb));
        }

        /// rotate_back_180 marks exactly the back pages.
        #[test]
        fn rotation_flags_backs_only((nf, nb, rev, al) in arb_case()) {
            let slots = interleave(nf, nb, rev, true, &al).unwrap();
            for s in slots { prop_assert_eq!(s.rotate_180, s.page.side == Side::Back); }
        }
    }
}
