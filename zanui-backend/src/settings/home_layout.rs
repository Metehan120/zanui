use serde::{Deserialize, Serialize};

/// A part of the Home page that can be moved or hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeSection {
    Spotlight,
    Continue,
    Trending,
    Popular,
    Upcoming,
    Recommended,
    Calendar,
}

impl HomeSection {
    pub const ALL: [Self; 7] = [
        Self::Spotlight,
        Self::Continue,
        Self::Trending,
        Self::Popular,
        Self::Upcoming,
        Self::Recommended,
        Self::Calendar,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Spotlight => "spotlight",
            Self::Continue => "continue",
            Self::Trending => "trending",
            Self::Popular => "popular",
            Self::Upcoming => "upcoming",
            Self::Recommended => "recommended",
            Self::Calendar => "calendar",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.name() == name)
    }
}

/// Every section once, in the order of the page, and whether it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct HomeLayout([(HomeSection, bool); HomeSection::ALL.len()]);

impl Default for HomeLayout {
    fn default() -> Self {
        Self(HomeSection::ALL.map(|section| (section, true)))
    }
}

impl HomeLayout {
    pub fn sections(&self) -> &[(HomeSection, bool)] {
        &self.0
    }

    pub fn visible(&self) -> impl Iterator<Item = HomeSection> + '_ {
        self.0
            .iter()
            .filter(|(_, shown)| *shown)
            .map(|(section, _)| *section)
    }

    pub fn shows(&self, section: HomeSection) -> bool {
        self.visible().any(|shown| shown == section)
    }

    pub fn show(&mut self, section: HomeSection, shown: bool) {
        for item in &mut self.0 {
            if item.0 == section {
                item.1 = shown;
            }
        }
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        if a.max(b) < self.0.len() {
            self.0.swap(a, b);
        }
    }
}

/// Plain names, so that a section this version does not know cannot make the settings unreadable.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    order: Vec<String>,
    hidden: Vec<String>,
}

impl From<Saved> for HomeLayout {
    fn from(saved: Saved) -> Self {
        let mut order = Vec::with_capacity(HomeSection::ALL.len());
        let known = saved
            .order
            .iter()
            .filter_map(|name| HomeSection::parse(name));
        // Sections missing from the file go last.
        for section in known.chain(HomeSection::ALL) {
            if !order.contains(&section) {
                order.push(section);
            }
        }
        let mut layout = Self::default();
        for (item, section) in layout.0.iter_mut().zip(order) {
            *item = (
                section,
                !saved.hidden.iter().any(|name| name == section.name()),
            );
        }
        layout
    }
}

impl From<HomeLayout> for Saved {
    fn from(layout: HomeLayout) -> Self {
        let name = |(section, _): &(HomeSection, bool)| section.name().to_owned();
        Self {
            order: layout.0.iter().map(name).collect(),
            hidden: layout.0.iter().filter(|item| !item.1).map(name).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_survives_saving_and_repairs_unknown_repeated_or_missing_sections() {
        let mut layout = HomeLayout::default();
        layout.swap(0, 6);
        layout.show(HomeSection::Popular, false);
        let text = toml::to_string(&layout).unwrap();
        assert_eq!(toml::from_str::<HomeLayout>(&text).unwrap(), layout);

        let repaired: HomeLayout = toml::from_str(
            r#"order = ["calendar", "podcasts", "calendar", "trending"]
               hidden = ["trending", "podcasts"]"#,
        )
        .unwrap();
        assert_eq!(
            repaired.visible().collect::<Vec<_>>(),
            [
                HomeSection::Calendar,
                HomeSection::Spotlight,
                HomeSection::Continue,
                HomeSection::Popular,
                HomeSection::Upcoming,
                HomeSection::Recommended,
            ]
        );
        assert_eq!(repaired.sections()[1], (HomeSection::Trending, false));
        assert_eq!(
            toml::from_str::<HomeLayout>("").unwrap(),
            HomeLayout::default()
        );
    }
}
