//! The page that shows the owner what a run of the reference images found.

use std::fmt::Write as _;

use coriolis_render::DeviceInfo;

use super::compare::SizeMismatch;
use super::record::Drawer;

/// Name of the page in its folder.
pub(crate) const PAGE_FILE: &str = "index.html";

/// The pictures a page can show of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Picture {
    /// The reference the owner validated.
    Reference,
    /// The picture drawn by this run.
    New,
    /// The new picture dimmed, with the changed pixels in a bright colour.
    Difference,
}

impl Picture {
    /// The name of the picture's file in the folder of the page.
    pub(crate) fn file(self, view: &str) -> String {
        let kind = match self {
            Self::Reference => "reference",
            Self::New => "new",
            Self::Difference => "difference",
        };
        format!("{view}.{kind}.png")
    }

    /// How the page titles the picture.
    fn caption(self) -> &'static str {
        match self {
            Self::Reference => "Reference",
            Self::New => "New",
            Self::Difference => "Difference",
        }
    }
}

/// What became of one view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Not one pixel changed beyond the thresholds.
    Identical,
    /// More pixels changed than the thresholds let pass.
    Differs {
        /// Number of pixels that changed.
        changed: u64,
        /// Number of pixels of the picture.
        total: u64,
    },
    /// The view has no reference yet.
    New,
    /// The reference and the new picture do not have the same size.
    SizeDiffers(SizeMismatch),
    /// The reference could not be read: why, with its file.
    Unreadable(String),
}

impl Verdict {
    /// Whether the view is as validated.
    pub(crate) fn is_identical(&self) -> bool {
        *self == Self::Identical
    }

    /// The pictures the page shows of the view.
    pub(crate) fn pictures(&self) -> &'static [Picture] {
        match self {
            Self::Identical => &[],
            Self::Differs { .. } => &[Picture::Reference, Picture::New, Picture::Difference],
            Self::SizeDiffers(_) => &[Picture::Reference, Picture::New],
            Self::New | Self::Unreadable(_) => &[Picture::New],
        }
    }

    /// What the page says of the view.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Identical => "identical".to_owned(),
            Self::Differs { changed, total } => {
                format!("{changed} pixels of {total} changed")
            }
            Self::New => "new: no reference yet".to_owned(),
            Self::SizeDiffers(mismatch) => mismatch.to_string(),
            Self::Unreadable(reason) => format!("the reference cannot be read: {reason}"),
        }
    }
}

/// How many views are identical, differ or are new.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Tally {
    /// Views identical to their reference.
    pub(crate) identical: usize,
    /// Views that differ from their reference or whose reference cannot be
    /// compared.
    pub(crate) differ: usize,
    /// Views without a reference.
    pub(crate) new: usize,
}

impl Tally {
    /// Counts the verdicts.
    pub(crate) fn of<'a>(verdicts: impl IntoIterator<Item = &'a Verdict>) -> Self {
        let mut tally = Self::default();
        for verdict in verdicts {
            match verdict {
                Verdict::Identical => tally.identical += 1,
                Verdict::New => tally.new += 1,
                Verdict::Differs { .. } | Verdict::SizeDiffers(_) | Verdict::Unreadable(_) => {
                    tally.differ += 1;
                }
            }
        }
        tally
    }

    /// Whether every view is as validated.
    pub(crate) fn all_identical(self) -> bool {
        self.differ == 0 && self.new == 0
    }

    /// The tally in words.
    pub(crate) fn text(self) -> String {
        format!(
            "{} views identical, {} differ, {} new",
            self.identical, self.differ, self.new
        )
    }
}

/// What a page shows.
pub(crate) struct PageContent<'a> {
    /// Each view and what became of it, in the order of the views file.
    pub(crate) views: &'a [(String, Verdict)],
    /// The card and driver that drew this run.
    pub(crate) device: &'a DeviceInfo,
    /// The views whose reference another card or driver drew, with what
    /// drew it.
    pub(crate) drawn_elsewhere: &'a [(&'a str, &'a Drawer)],
}

/// Text as it can stand in a page.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Look of the page.
const STYLE: &str = "body { font-family: sans-serif; background: #1e1f22; color: #e6e6e6; margin: 2em; }\n\
    .warning { background: #7a2e00; border: 3px solid #ff8c1a; padding: 1em; font-size: 1.2em; }\n\
    .pictures { display: flex; gap: 1em; }\n\
    figure { flex: 1; margin: 0; }\n\
    img { width: 100%; border: 1px solid #555; }\n\
    .differs { color: #ff6b6b; } .new { color: #ffd166; } .identical { color: #8bd17c; }";

/// The text of the page.
pub(crate) fn page_text(content: &PageContent<'_>) -> String {
    let tally = Tally::of(content.views.iter().map(|(_, verdict)| verdict));
    let device = format!(
        "{}, driver {}",
        escaped(&content.device.name),
        escaped(&content.device.driver)
    );
    let mut page = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Coriolis reference images</title>\n<style>\n{STYLE}\n</style>\n</head>\n<body>\n\
         <h1>Reference images</h1>\n<p>{}. Drawn by {device}.</p>\n",
        tally.text()
    );
    if !content.drawn_elsewhere.is_empty() {
        page.push_str(
            "<div class=\"warning\"><p><strong>These references were drawn by another graphics \
             card or driver than this run: their differences may come from the driver, not from \
             a change of the engine.</strong></p>\n<ul>\n",
        );
        for (view, drawer) in content.drawn_elsewhere {
            let _ = writeln!(
                page,
                "<li>{}: {}, driver {}, validated on {}</li>",
                escaped(view),
                escaped(&drawer.card),
                escaped(&drawer.driver),
                escaped(&drawer.validated)
            );
        }
        page.push_str("</ul></div>\n");
    }
    for (view, verdict) in content
        .views
        .iter()
        .filter(|(_, verdict)| !verdict.is_identical())
    {
        let class = if *verdict == Verdict::New {
            "new"
        } else {
            "differs"
        };
        let _ = writeln!(
            page,
            "<h2 class=\"{class}\">{}: {}</h2>\n<div class=\"pictures\">",
            escaped(view),
            escaped(&verdict.text())
        );
        for picture in verdict.pictures() {
            let file = escaped(&picture.file(view));
            let _ = writeln!(
                page,
                "<figure><a href=\"{file}\"><img src=\"{file}\" alt=\"{}\"></a>\
                 <figcaption>{}</figcaption></figure>",
                picture.caption(),
                picture.caption()
            );
        }
        page.push_str("</div>\n");
    }
    let identical: Vec<String> = content
        .views
        .iter()
        .filter(|(_, verdict)| verdict.is_identical())
        .map(|(view, _)| escaped(view))
        .collect();
    if !identical.is_empty() {
        let _ = writeln!(
            page,
            "<h2 class=\"identical\">Identical</h2>\n<p>{}</p>",
            identical.join(", ")
        );
    }
    page.push_str("</body>\n</html>\n");
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> DeviceInfo {
        DeviceInfo {
            name: "NVIDIA GeForce RTX 4070 Ti".to_owned(),
            driver: "NVIDIA 616.92".to_owned(),
        }
    }

    fn views() -> Vec<(String, Verdict)> {
        vec![
            ("avenue".to_owned(), Verdict::Identical),
            (
                "room".to_owned(),
                Verdict::Differs {
                    changed: 42,
                    total: 2_073_600,
                },
            ),
            ("sample_models".to_owned(), Verdict::New),
            ("street".to_owned(), Verdict::Identical),
        ]
    }

    fn images_of(page: &str, view: &str) -> usize {
        page.matches(&format!("<img src=\"{view}.")).count()
    }

    #[test]
    fn every_view_is_listed_with_its_verdict() {
        let views = views();
        let page = page_text(&PageContent {
            views: &views,
            device: &device(),
            drawn_elsewhere: &[],
        });
        assert!(page.contains("2 views identical, 1 differ, 1 new"));
        assert!(page.contains("room: 42 pixels of 2073600 changed"));
        assert!(page.contains("sample_models: new: no reference yet"));
        assert!(page.contains("avenue, street"));
        assert!(page.contains("NVIDIA GeForce RTX 4070 Ti, driver NVIDIA 616.92"));
        assert!(!page.contains("class=\"warning\""));
    }

    #[test]
    fn a_view_that_differs_shows_three_pictures_and_a_new_one_one() {
        let views = views();
        let page = page_text(&PageContent {
            views: &views,
            device: &device(),
            drawn_elsewhere: &[],
        });
        assert_eq!(images_of(&page, "room"), 3);
        for picture in [Picture::Reference, Picture::New, Picture::Difference] {
            assert!(page.contains(&picture.file("room")));
        }
        assert_eq!(images_of(&page, "sample_models"), 1);
        assert!(page.contains(&Picture::New.file("sample_models")));
        assert_eq!(images_of(&page, "avenue"), 0);
    }

    #[test]
    fn references_drawn_by_another_card_or_driver_are_announced_at_the_top() {
        let views = views();
        let drawer = Drawer {
            card: "NVIDIA GeForce RTX 4070 Ti".to_owned(),
            driver: "NVIDIA 600.01".to_owned(),
            validated: "2026-12-19".to_owned(),
        };
        let page = page_text(&PageContent {
            views: &views,
            device: &device(),
            drawn_elsewhere: &[("room", &drawer)],
        });
        let warning = page.find("class=\"warning\"").unwrap();
        assert!(warning < page.find("<h2").unwrap());
        assert!(page.contains("room: NVIDIA GeForce RTX 4070 Ti, driver NVIDIA 600.01"));
    }

    #[test]
    fn tallies_count_unreadable_and_resized_references_as_differing() {
        let mismatch = SizeMismatch {
            reference: (1, 1),
            new: (2, 2),
        };
        let verdicts = [
            Verdict::Identical,
            Verdict::SizeDiffers(mismatch),
            Verdict::Unreadable("damaged".to_owned()),
            Verdict::New,
        ];
        let tally = Tally::of(&verdicts);
        assert_eq!(
            tally,
            Tally {
                identical: 1,
                differ: 2,
                new: 1,
            }
        );
        assert!(!tally.all_identical());
        assert!(Tally::of(&[Verdict::Identical]).all_identical());
        assert_eq!(Verdict::SizeDiffers(mismatch).pictures().len(), 2);
    }

    #[test]
    fn text_from_the_driver_cannot_break_the_page() {
        assert_eq!(escaped("<b>\"A&B\""), "&lt;b&gt;&quot;A&amp;B&quot;");
    }
}
