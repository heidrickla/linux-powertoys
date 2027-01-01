//! Coordinates are ten-thousandths of the work area, independent of scaling or dock position.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Zone {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    fn valid(&self) -> bool {
        (1000..=10000).contains(&self.width)
            && (1000..=10000).contains(&self.height)
            && (0..=10000 - self.width).contains(&self.x)
            && (0..=10000 - self.height).contains(&self.y)
    }
    fn intersects(&self, b: &Self) -> bool {
        self.x < b.x + b.width
            && self.y < b.y + b.height
            && b.x < self.x + self.width
            && b.y < self.y + self.height
    }
    pub fn pixel_bounds(&self, m: &Monitor, gap: i32) -> (i32, i32, i32, i32) {
        // The stored coordinates round thirds to 3333 and 6667. Use the exact
        // fractions at those edges so a wide desktop never loses a column pixel.
        let edge = |q: i32, n: i32| {
            let (num, den) = match q {
                3333 => (1, 3),
                6667 => (2, 3),
                _ => (q, 10000),
            };
            gap + ((i64::from(n - gap) * i64::from(num) + den / 2) / den) as i32
        };
        let x = edge(self.x, m.width);
        let y = edge(self.y, m.height);
        (
            x + m.x,
            y + m.y,
            edge(self.x + self.width, m.width) - x - gap,
            edge(self.y + self.height, m.height) - y - gap,
        )
    }
}

pub const THIRDS: usize = 4;

pub const PRESETS: &[&str] = &[
    "Full screen",
    "Columns",
    "Main + stack",
    "Stack + main",
    "Three columns",
    "Four corners",
    "Top + two",
    "Rows",
    "Focus",
];

pub fn preset(index: usize, split: i32) -> Vec<Zone> {
    let a = split.clamp(20, 80) * 100;
    let b = 10000 - a;
    let z = Zone::new;
    match index {
        1 => vec![z(0, 0, a, 10000), z(a, 0, b, 10000)],
        2 => vec![z(0, 0, a, 10000), z(a, 0, b, 5000), z(a, 5000, b, 5000)],
        3 => vec![z(0, 0, a, 5000), z(0, 5000, a, 5000), z(a, 0, b, 10000)],
        THIRDS => vec![
            z(0, 0, 3333, 10000),
            z(3333, 0, 3334, 10000),
            z(6667, 0, 3333, 10000),
        ],
        5 => vec![
            z(0, 0, a, 5000),
            z(a, 0, b, 5000),
            z(0, 5000, a, 5000),
            z(a, 5000, b, 5000),
        ],
        6 => vec![z(0, 0, 10000, a), z(0, a, 5000, b), z(5000, a, 5000, b)],
        7 => vec![z(0, 0, 10000, a), z(0, a, 10000, b)],
        8 => vec![z(b / 2, 0, a, 10000)],
        _ => vec![z(0, 0, 10000, 10000)],
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Monitor {
    pub connector: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub index: i32,
    pub primary: bool,
}

impl Monitor {
    /// GTK can list every cable in a mirror. Use one target for each
    /// rectangle and the same connector order as the Shell companion.
    pub fn logical(mut outputs: Vec<Self>) -> Vec<Self> {
        let area = |m: &Self| (m.x, m.y, m.width, m.height);
        outputs.sort_by(|a, b| area(a).cmp(&area(b)).then(a.connector.cmp(&b.connector)));
        outputs.dedup_by_key(|m| area(m));
        outputs
    }

    /// Keep the shared rectangle clear of panels on either input.
    pub fn combined(monitors: &[Self]) -> Option<Self> {
        let [left, right] = monitors else { return None };
        let top = left.y.max(right.y);
        let bottom = left
            .y
            .checked_add(left.height)?
            .min(right.y.checked_add(right.height)?);
        if left.connector == right.connector
            || left.x.checked_add(left.width)? != right.x
            || left.width <= 0
            || right.width <= 0
            || bottom.checked_sub(top)? < 144
        {
            return None;
        }
        Some(Self {
            x: left.x,
            y: top,
            width: left.width.checked_add(right.width)?,
            height: bottom - top,
            ..left.clone()
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Window {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub above: bool,
    pub monitor: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    pub minimized: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Status {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<Window>,
    #[serde(default)]
    pub supports_span: bool,
    pub shortcuts: Vec<String>,
    pub undo: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Screen {
    pub connector: String,
    pub zones: Vec<Zone>,
    pub preset: usize,
    pub split: i32,
}

pub const CUSTOM: usize = 9;

impl Screen {
    pub fn set(&mut self, index: usize, split: i32) {
        self.preset = index;
        self.split = split;
        self.zones = preset(index, split);
    }
    pub fn adjustable(&self) -> bool {
        matches!(self.preset, 1 | 2 | 3 | 5 | 6 | 7 | 8)
    }
    fn valid(&self) -> bool {
        !self.connector.is_empty()
            && self.connector.len() < 200
            && (20..=80).contains(&self.split)
            && (1..=9).contains(&self.zones.len())
            && (self.preset == CUSTOM
                || (self.preset < PRESETS.len() && self.zones == preset(self.preset, self.split)))
            && self.zones.iter().all(Zone::valid)
            && self
                .zones
                .iter()
                .enumerate()
                .all(|(i, z)| !self.zones[..i].iter().any(|other| z.intersects(other)))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Span {
    #[serde(flatten)]
    pub canvas: Screen,
    pub right: String,
}

impl Span {
    pub fn fits(&self, monitors: &[Monitor]) -> bool {
        Monitor::combined(monitors).is_some()
            && self.canvas.connector == monitors[0].connector
            && self.right == monitors[1].connector
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Plan {
    // Keep individual layouts intact while the two inputs share a canvas.
    pub screens: Vec<Screen>,
    pub gap: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
}

impl Plan {
    pub fn for_desktop(monitors: &[Monitor]) -> Self {
        let screens = monitors
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let (preset_id, split) = if i == 0 { (2, 62) } else { (1, 50) };
                Screen {
                    connector: m.connector.clone(),
                    zones: preset(preset_id, split),
                    preset: preset_id,
                    split,
                }
            })
            .collect();
        Self {
            screens,
            gap: 10,
            span: None,
        }
    }
    pub fn join(&mut self, monitors: &[Monitor]) -> bool {
        let [left, right] = self.screens.as_slice() else {
            return false;
        };
        let mut canvas = left.clone();
        canvas.set(THIRDS, 50);
        let span = Span {
            canvas,
            right: right.connector.clone(),
        };
        if !span.fits(monitors) {
            return false;
        }
        self.span = Some(span);
        true
    }
    pub fn surfaces(&self) -> &[Screen] {
        match &self.span {
            Some(pair) => std::slice::from_ref(&pair.canvas),
            None => &self.screens,
        }
    }
    pub fn surfaces_mut(&mut self) -> &mut [Screen] {
        match &mut self.span {
            Some(pair) => std::slice::from_mut(&mut pair.canvas),
            None => &mut self.screens,
        }
    }
    pub fn source_index(&self, source: &Plan, screen: &Screen) -> Option<usize> {
        if self.span.as_ref().map(|s| &s.right) != source.span.as_ref().map(|s| &s.right) {
            return None;
        }
        source
            .surfaces()
            .iter()
            .position(|s| s.connector == screen.connector)
    }
    pub fn validate(&self) -> bool {
        (0..=32).contains(&self.gap)
            && (1..=32).contains(&self.screens.len())
            && self.screens.iter().all(Screen::valid)
            && self.span.as_ref().is_none_or(|pair| {
                pair.canvas.valid()
                    && pair.canvas.connector != pair.right
                    && [&pair.canvas.connector, &pair.right]
                        .iter()
                        .all(|name| self.screens.iter().any(|s| s.connector == **name))
            })
            && self
                .screens
                .iter()
                .map(|s| &s.connector)
                .collect::<BTreeSet<_>>()
                .len()
                == self.screens.len()
    }
    pub fn adapted(&self, monitors: &[Monitor]) -> Self {
        let mut plan = Self::for_desktop(monitors);
        plan.gap = self.gap;
        plan.span = self.span.clone().filter(|s| s.fits(monitors));
        for screen in &mut plan.screens {
            if let Some(saved) = self
                .screens
                .iter()
                .find(|s| s.connector == screen.connector)
            {
                screen.clone_from(saved);
            }
        }
        plan
    }
    pub fn placement(&self, screen: usize, zone: usize, id: u64) -> Option<Placement> {
        let target = self.surfaces().get(screen)?;
        Some(Placement {
            id,
            connector: target.connector.clone(),
            right: self.span.as_ref().map(|s| s.right.clone()),
            zone: target.zones.get(zone)?.clone(),
            gap: self.gap,
        })
    }
    pub fn count(&self) -> usize {
        self.surfaces().iter().map(|s| s.zones.len()).sum()
    }
    pub fn read(path: &Path) -> Result<Option<Self>, String> {
        let Some(plan) = read_json::<Self>(path)? else {
            return Ok(None);
        };
        if !plan.validate() {
            return Err("Layout file contains invalid zones".into());
        }
        Ok(Some(plan))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Placement {
    pub id: u64,
    pub connector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
    pub zone: Zone,
    pub gap: i32,
}

impl Placement {
    pub fn matches(&self, status: &Status) -> bool {
        let combined;
        let m = if let Some(right) = &self.right {
            let Some(area) = Monitor::combined(&status.monitors) else {
                return false;
            };
            if area.connector != self.connector || *right != status.monitors[1].connector {
                return false;
            }
            combined = area;
            &combined
        } else {
            let Some(area) = status
                .monitors
                .iter()
                .find(|m| m.connector == self.connector)
            else {
                return false;
            };
            area
        };
        let (x, y, w, h) = self.zone.pixel_bounds(m, self.gap);
        status.windows.iter().any(|a| {
            a.id == self.id
                && (self.right.is_some() || a.monitor == m.index)
                && !a.minimized
                && [(a.x, x), (a.y, y), (a.width, w), (a.height, h)]
                    .into_iter()
                    .all(|(p, q)| p.abs_diff(q) <= 2)
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub plan: Plan,
    // Never persist window titles. Multiple windows of an app need an explicit choice.
    pub apps: Vec<Vec<Option<String>>>,
}

pub type Targets = Vec<Vec<Option<u64>>>;

impl Profile {
    pub fn capture(name: String, plan: &Plan, selected: &Targets, windows: &[Window]) -> Self {
        let apps = plan
            .surfaces()
            .iter()
            .enumerate()
            .map(|(i, s)| {
                s.zones
                    .iter()
                    .enumerate()
                    .map(|(j, _)| {
                        let id = selected.get(i)?.get(j)?.as_ref()?;
                        windows
                            .iter()
                            .find(|w| w.id == *id && !w.app.is_empty())
                            .map(|w| w.app.clone())
                    })
                    .collect()
            })
            .collect();
        Self {
            name,
            plan: plan.clone(),
            apps,
        }
    }
    pub fn recall(&self, plan: &Plan, windows: &[Window]) -> Targets {
        let mut used = BTreeSet::new();
        plan.surfaces()
            .iter()
            .map(|s| {
                s.zones
                    .iter()
                    .enumerate()
                    .map(|(j, _)| {
                        let i = plan.source_index(&self.plan, s)?;
                        let app = self.apps.get(i)?.get(j)?.as_ref()?;
                        let mut hits = windows.iter().filter(|w| w.app == *app);
                        let first = hits.next()?;
                        if hits.next().is_some() || !used.insert(first.id) {
                            return None;
                        }
                        Some(first.id)
                    })
                    .collect()
            })
            .collect()
    }
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read preferences. {e}")),
    };
    if bytes.len() > 1024 * 1024 {
        return Err("Preferences exceed 1 MiB.".into());
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "Preferences are not valid JSON.".into())
}

pub fn save_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path.parent().ok_or("No configuration folder")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let f = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer(&f, value).map_err(|e| e.to_string())?;
    f.as_file().sync_all().map_err(|e| e.to_string())?;
    f.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    fn monitor(n: i32) -> Monitor {
        Monitor {
            connector: format!("HDMI-{n}"),
            x: if n == 0 { -1920 } else { 0 },
            y: 30,
            width: 1919,
            height: 1050,
            primary: n == 1,
            index: n,
        }
    }
    #[test]
    fn mirrored_connectors_share_one_layout_in_either_order() {
        let left = Monitor {
            connector: "DP-3".into(),
            width: 1920,
            ..monitor(0)
        };
        let clone = Monitor {
            connector: "HDMI-2".into(),
            index: 2,
            ..left.clone()
        };
        let right = monitor(1);
        let mut outputs = vec![clone, right.clone(), left.clone()];
        for _ in 0..2 {
            let logical = Monitor::logical(outputs.clone());
            assert_eq!(logical, [left.clone(), right.clone()]);
            let mut plan = Plan::for_desktop(&logical);
            assert!(plan.join(&logical));
            assert_eq!(plan.count(), 3);
            outputs.reverse();
        }
        // An overlap is not a mirror. Keep both targets.
        outputs[0].width -= 1;
        assert_eq!(Monitor::logical(outputs).len(), 3);
    }
    proptest! {
        #![proptest_config(ProptestConfig{cases:320,rng_seed:proptest::test_runner::RngSeed::Fixed(3004),..ProptestConfig::default()})]
        #[test]
        fn templates_fit_each_display(i in 0..PRESETS.len(),ratio in 20..=80i32,g in 0..33i32,w in 640..8193i32){
            let mut m=monitor(0);
            m.width=w;
            let mut p=Plan::for_desktop(&[m.clone(),monitor(1)]);
            p.screens[0].set(i,ratio);
            p.gap=g;
            prop_assert!(p.validate());
            for z in &p.screens[0].zones{
                let (x,y,width,height)=z.pixel_bounds(&m,g);
                prop_assert!(width>0 && height>0 && x>=m.x+g && y>=m.y+g);
                prop_assert!(x+width<=m.x+m.width-g && y+height<=m.y+m.height-g);
            }
        }
    }
    proptest! {
        #![proptest_config(ProptestConfig{cases:512,rng_seed:proptest::test_runner::RngSeed::Fixed(9124),..ProptestConfig::default()})]
        #[test]
        fn thirds_fill_the_usable_width_without_rounding_drift(
            w in 1280..=17000i32, g in 0..=32i32, origin in -4800..2600i32
        ){
            let area = Monitor { x: origin, width:w, ..monitor(0) };
            let frames:Vec<_> = preset(THIRDS,50).iter().map(|z| z.pixel_bounds(&area,g)).collect();
            let usable = w - 4*g;
            let mut cursor = origin + g;
            for (x,y,width,height) in frames {
                prop_assert_eq!(x,cursor);
                prop_assert!((usable/3..=(usable+2)/3).contains(&width));
                prop_assert_eq!((y,height),(area.y+g,area.height-2*g));
                cursor += width+g;
            }
            prop_assert_eq!(cursor,origin+w);
        }
    }

    #[test]
    fn a_shared_area_needs_two_neighbors_and_uses_their_common_height() {
        let left = Monitor {
            x: -2560,
            y: -12,
            width: 2560,
            height: 1440,
            ..monitor(0)
        };
        let right = Monitor {
            x: 0,
            y: 32,
            width: 2560,
            height: 1408,
            ..monitor(1)
        };
        let area = Monitor::combined(&[left.clone(), right.clone()]).unwrap();
        assert_eq!(
            (area.x, area.y, area.width, area.height),
            (-2560, 32, 5120, 1396)
        );
        assert!(Monitor::combined(std::slice::from_ref(&left)).is_none());
        for other in [
            Monitor {
                x: -2560,
                y: 1428,
                ..right.clone()
            },
            Monitor {
                x: 22,
                ..right.clone()
            },
            Monitor {
                x: -1,
                ..right.clone()
            },
            Monitor {
                y: 1428,
                ..right.clone()
            },
            Monitor {
                connector: left.connector.clone(),
                ..right.clone()
            },
        ] {
            assert!(Monitor::combined(&[left.clone(), other]).is_none());
        }
        assert!(Monitor::combined(&[left, right, monitor(2)]).is_none());
    }

    #[test]
    fn saved_span_keeps_the_physical_pair_and_verifies_frames_on_either_side() {
        let mut monitors = vec![monitor(0), monitor(1)];
        monitors[0].width = 1920;
        let mut plan = Plan::for_desktop(&monitors);
        let separate = plan.clone();
        assert!(plan.join(&monitors));
        assert_eq!(plan.count(), 3);
        let placement = plan.placement(0, 1, 23).unwrap();
        assert!(plan.placement(1, 0, 24).is_none());
        let area = Monitor::combined(&monitors).unwrap();
        let (x, y, width, height) = placement.zone.pixel_bounds(&area, plan.gap);
        let mut info = Status {
            monitors: monitors.clone(),
            windows: vec![Window {
                id: 23,
                x,
                y,
                width,
                height,
                monitor: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(placement.matches(&info));
        info.windows[0].monitor = 0;
        assert!(placement.matches(&info));
        info.windows[0].width -= 10;
        assert!(!placement.matches(&info));
        info.windows[0].width = width;
        info.monitors[1].connector = "new input".into();
        assert!(!placement.matches(&info));
        assert!(plan.adapted(&info.monitors).span.is_none());
        assert_eq!(plan.screens, separate.screens);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("desk.json");
        save_json(&path, &plan).unwrap();
        assert_eq!(Plan::read(&path), Ok(Some(plan.clone())));
        for bad in ["HDMI-0", "missing", ""] {
            plan.span.as_mut().unwrap().right = bad.to_string();
            assert!(!plan.validate());
        }
        assert!(
            serde_json::to_value(&separate)
                .unwrap()
                .get("span")
                .is_none()
        );
    }

    #[test]
    fn changing_connectors_never_retargets_an_existing_profile() {
        let a = monitor(1);
        let b = monitor(2);
        let p = Plan::for_desktop(&[a.clone(), b.clone()]);
        let ws = vec![Window {
            id: 10,
            app: "editor".into(),
            title: "sensitive report".into(),
            ..Window::default()
        }];
        let profile = Profile::capture("Working".into(), &p, &vec![vec![Some(10)]], &ws);
        assert!(
            !serde_json::to_string(&profile)
                .unwrap()
                .contains("sensitive")
        );
        let swapped = p.adapted(&[b.clone(), a.clone()]);
        assert_eq!(profile.recall(&swapped, &ws)[1][0], Some(10));
        assert_eq!(
            profile.recall(
                &p,
                &[
                    ws[0].clone(),
                    Window {
                        id: 11,
                        app: "editor".into(),
                        ..Default::default()
                    }
                ]
            )[0][0],
            None
        );
        assert_eq!(profile.recall(&p.adapted(&[b]), &ws)[0][0], None);
    }
    #[test]
    fn custom_plans_need_distinct_non_overlapping_slots_and_keyboard_access() {
        let mut plan = Plan::for_desktop(&[monitor(0)]);
        plan.screens[0].preset = CUSTOM;
        plan.screens[0].zones = (0..9)
            .map(|n| Zone::new((n % 3) * 3333, (n / 3) * 3333, 3333, 3333))
            .collect();
        assert!(plan.validate());
        let mut extra = plan.clone();
        extra.screens[0].zones = (0..10)
            .map(|n| Zone::new(n * 1000, 0, 1000, 10000))
            .collect();
        assert!(!extra.validate());
        plan.screens[0].zones[1].x -= 1;
        assert!(!plan.validate());
        plan.screens[0].zones.clear();
        assert!(!plan.validate());
    }

    #[test]
    fn plan_roundtrips_and_rejects_bad_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desk.json");
        let mut p = Plan::for_desktop(&[monitor(0)]);
        assert_eq!(Plan::read(&path), Ok(None));
        save_json(&path, &p).unwrap();
        assert_eq!(Plan::read(&path), Ok(Some(p.clone())));
        p.screens[0].zones[0].x = i32::MAX;
        save_json(&path, &p).unwrap();
        assert!(Plan::read(&path).is_err());
        p.screens[0].zones.clear();
        assert!(!p.validate());
    }
}
