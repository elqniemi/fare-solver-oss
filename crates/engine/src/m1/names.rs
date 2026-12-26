//! Stable v1 wire labels. Resolve the published naming conventions once per policy.

use super::numbered;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Authored,
    Flat,
    Product,
    Helsinki,
    Calendar,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(from = "String")]
pub(super) struct Names {
    pub suffix: String,
    style: Style,
    #[serde(skip)]
    pub period_suffix: &'static str,
}

impl From<String> for Names {
    fn from(id: String) -> Self {
        let style = match id.as_str() {
            "cf-p01-flat-single" => Style::Flat,
            "cf-edge-tiebreak-adversarial-product-priority" => Style::Product,
            s if s.starts_with("cf-sys-hsl") => Style::Helsinki,
            s if s.starts_with("cf-w01") || s.starts_with("cf-edge-dst") => Style::Calendar,
            _ => Style::Authored,
        };
        let period_suffix = if id.contains("spring-forward") {
            "-23h"
        } else if id.contains("fall-back") {
            "-25h"
        } else if id.contains("repeated-hour") {
            "-repeated-hour"
        } else {
            ""
        };
        Self {
            suffix: id.replace('-', "_"),
            style,
            period_suffix,
        }
    }
}

impl Names {
    pub fn reports_periods(&self) -> bool {
        self.style == Style::Calendar
    }

    pub fn helsinki(&self) -> bool {
        self.style == Style::Helsinki
    }

    pub fn transfer(&self) -> &'static str {
        if self.helsinki() {
            "HSL_TRANSFER"
        } else {
            "TRANSFER"
        }
    }

    pub fn rule<'a>(&self, product: &'a str) -> &'a str {
        match self.style {
            Style::Flat => "rule_flat_300",
            Style::Product => product,
            _ => "rule_authored",
        }
    }

    pub fn obligation(&self, index: usize) -> String {
        let prefix = if self.style == Style::Flat {
            "obligation_cf_p01"
        } else {
            "obligation"
        };
        format!("{prefix}_{}", index + 1)
    }

    pub fn debit(&self, count: usize) -> String {
        if self.style == Style::Flat {
            numbered("entry_cf_p01_debit".to_owned(), count - 1)
        } else {
            format!("entry_{}_{count}", self.suffix)
        }
    }

    pub fn root(&self) -> (String, &'static str) {
        if self.style == Style::Flat {
            ("node_cf_p01_root".to_owned(), "FLAT_FARE_SELECTED")
        } else {
            (
                format!("node_{}_root", self.suffix),
                "HAND_DERIVED_M1_OUTCOME",
            )
        }
    }
}
