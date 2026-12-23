//! The selection rule for every receipt it accepts.

use super::*;

#[kani::proof]
#[kani::unwind(7)]
fn a_verdict_names_a_candidate_that_beats_copying_or_identity() {
    let candidates = BundleVariant::CANDIDATES.map(|variant| Candidate {
        variant,
        hits: kani::any(),
        discordant: kani::any(),
    });
    let (tokens, copied): (u64, u64) = kani::any();
    let sample = if kani::any() {
        SelectionSample::Dev
    } else {
        SelectionSample::TrainCv
    };
    let evidence = if kani::any() {
        SelectionEvidence::new(sample, tokens, copied, candidates)
    } else {
        let profiles = [(); 5].map(|()| CandidateProfile {
            ner_hits: kani::any(),
            rivals: kani::any(),
        });
        SelectionEvidence::with_profiles(sample, tokens, copied, candidates, profiles)
    };
    let Some(evidence) = evidence else { return };
    let (variant, hits, _) = evidence.verdict();
    kani::cover!(variant != BundleVariant::Identity);
    let row = candidates
        .iter()
        .find(|candidate| candidate.variant == variant)
        .unwrap();
    assert_eq!(row.hits, hits);
    assert!(variant == BundleVariant::Identity || hits > copied);
}
