// Audit model: ChatGPT (GPT-6.3 Astra, Max)
// Audit date: 2026-12-25

//! An external crate can exhaustively match the public classification surface.
//! Keep the matches exhaustive so variant changes require an explicit review
//! against the crate's pre-1.0 versioning policy.

use attribute_styling::{Classification, Classifier};

fn classifier_name(value: &Classifier) -> &'static str {
    match value {
        Classifier::EqualInterval { .. } => "equal_interval",
        Classifier::Quantile { .. } => "quantile",
        Classifier::Pretty { .. } => "pretty",
        Classifier::Jenks { .. } => "jenks",
        Classifier::StandardDeviation { .. } => "standard_deviation",
        Classifier::Manual { .. } => "manual",
    }
}

fn classification_name(value: &Classification) -> &'static str {
    match value {
        Classification::Single => "single",
        Classification::Categorical { .. } => "categorical",
        Classification::Numeric { classifier, .. } => classifier_name(classifier),
        Classification::ContinuousNormalized { .. } => "continuous_normalized",
        Classification::Continuous { .. } => "continuous",
    }
}

#[test]
fn downstream_matches_cover_the_public_classifier_families() {
    for (classifier, expected) in [
        (Classifier::Jenks { classes: 3 }, "jenks"),
        (
            Classifier::StandardDeviation { classes: 3 },
            "standard_deviation",
        ),
    ] {
        let classification = Classification::Numeric {
            attribute: "elevation".into(),
            classifier,
        };
        assert_eq!(classification_name(&classification), expected);
    }
}
