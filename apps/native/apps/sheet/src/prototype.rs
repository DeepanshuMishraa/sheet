//! Live canvas playback. Session state and sampled styles never reach the transaction log.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use rune::{Drag, Key, KeyEvent, Phase, Tx};
use sheet_css::cascade::DynamicState;
use sheet_css::style::Overflow;
use sheet_model::interactions::{Action, PreviewDevice, Transition, Trigger, web_url};
use sheet_model::{Document, Node, NodeId, PageId};

use crate::{App, editor::Editor, playback::Playback};

type Frame = (
    Rc<Document>,
    Rc<sheet_css::StyledTree>,
    Rc<sheet_layout::Layout>,
);
type Declarations = HashMap<NodeId, BTreeMap<String, String>>;

pub(crate) struct Prototype {
    entry: NodeId,
    pub current: NodeId,
    pub hovered: Option<NodeId>,
    pub focused: Option<NodeId>,
    active: Option<NodeId>,
    key_focus: bool,
    device: PreviewDevice,
    device_picker: bool,
    hotspots: bool,
    hotspots_until: Option<f64>,
    pub render: Option<Frame>,
    basis: Option<Frame>,
    declarations: Declarations,
    animations: HashMap<NodeId, Playback>,
    transitions: HashMap<NodeId, crate::playback::LiveTransition>,
    attrs: HashMap<NodeId, BTreeMap<String, Option<String>>>,
    animation_names: HashMap<NodeId, String>,
    fields: HashMap<NodeId, rune::TextEdit>,
    animating: bool,
    scroll: HashMap<NodeId, [f32; 2]>,
    timers: Vec<(f64, Action)>,
    visible: HashSet<NodeId>,
    revision: i64,
    canvas_version: u64,
    mode: Option<String>,
    trail: Vec<NodeId>,
    original: (PageId, Option<NodeId>, [f32; 2], f32),
    camera: Option<Camera>,
    scene_orbits: HashMap<NodeId, [f32; 2]>,
    orbit_drag: Option<(NodeId, [f32; 2])>,
}

struct Camera {
    from: [f32; 2],
    to: [f32; 2],
    start: f64,
}

pub(crate) fn frame_for(doc: &Document, id: &str) -> Option<NodeId> {
    let mut at = doc.nodes.get(id)?;
    while let Some(parent) = at.parent_id().filter(|id| !doc.is_page_node(id)) {
        at = doc.nodes.get(parent)?;
    }
    (at.as_element().is_some() && !doc.is_page_node(at.id())).then(|| at.id().to_owned())
}

fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
}

fn tree_ids(doc: &Document, root: &str) -> Vec<NodeId> {
    std::iter::once(root.to_owned())
        .chain(doc.descendants(&doc.index(), root))
        .collect()
}

fn focusable(doc: &Document, id: &str) -> bool {
    doc.element(id).is_some_and(|e| {
        !e.attributes.contains_key("disabled")
            && !e
                .attributes
                .get("tabindex")
                .is_some_and(|value| value == "-1")
            && (e.attributes.contains_key("tabindex")
                || matches!(
                    e.tag.as_str(),
                    "input" | "textarea" | "button" | "select" | "summary"
                )
                || (e.tag == "a" && e.attributes.contains_key("href"))
                || doc
                    .interactions(id)
                    .iter()
                    .any(|item| item.trigger == Trigger::Click))
    })
}

fn parent_chain(doc: &Document, from: Option<&str>, frame: &str) -> Vec<NodeId> {
    let mut ids = Vec::new();
    let mut at = from;
    while let Some(id) = at {
        ids.push(id.to_owned());
        if id == frame {
            return ids;
        }
        at = doc.nodes.get(id).and_then(Node::parent_id);
    }
    Vec::new()
}

impl Prototype {
    fn new(ed: &Editor, frame: NodeId) -> Self {
        Self {
            entry: frame.clone(),
            current: frame,
            hovered: None,
            focused: None,
            active: None,
            key_focus: false,
            device: PreviewDevice::Frame,
            device_picker: false,
            hotspots: false,
            hotspots_until: None,
            render: None,
            basis: None,
            declarations: HashMap::new(),
            animations: HashMap::new(),
            transitions: HashMap::new(),
            attrs: HashMap::new(),
            animation_names: HashMap::new(),
            fields: HashMap::new(),
            animating: false,
            scroll: HashMap::new(),
            timers: Vec::new(),
            visible: HashSet::new(),
            revision: ed.revision(),
            canvas_version: ed.version,
            mode: None,
            trail: Vec::new(),
            original: (ed.page.clone(), ed.selected.clone(), ed.pan, ed.zoom),
            camera: None,
            scene_orbits: HashMap::new(),
            orbit_drag: None,
        }
    }

    fn state(&self) -> DynamicState<'_> {
        DynamicState {
            hovered: self.hovered.as_deref(),
            active: self.active.as_deref(),
            focus: self.focused.as_deref(),
            focus_visible: self.key_focus,
        }
    }

    fn reset_frame(&mut self, doc: &Document, clock: f64) {
        self.hovered = None;
        self.focused = None;
        self.active = None;
        self.orbit_drag = None;
        self.scroll.clear();
        self.visible.clear();
        self.animations.clear();
        self.animating = false;
        self.transitions.clear();
        self.declarations.clear();
        self.timers = tree_ids(doc, &self.current)
            .iter()
            .flat_map(|id| doc.interactions(id))
            .filter_map(|item| match item.trigger {
                Trigger::AfterDelay { ms } => Some((clock + f64::from(ms) / 1000.0, item.action)),
                _ => None,
            })
            .collect();
    }

    fn runtime_doc(&self, doc: &Document) -> Document {
        let mut live = doc.clone();
        for (id, attrs) in &self.attrs {
            let Some(Node::Element(node)) = live.nodes.get_mut(id) else {
                continue;
            };
            for (name, value) in attrs {
                if let Some(value) = value {
                    node.attributes.insert(name.clone(), value.clone());
                } else {
                    node.attributes.remove(name);
                }
            }
        }
        for (id, name) in &self.animation_names {
            if let Some(Node::Element(node)) = live.nodes.get_mut(id) {
                node.styles.insert("animation-name".into(), name.clone());
            }
        }
        if let Some(mode) = &self.mode {
            for id in [
                Some(self.current.as_str()),
                doc.nodes.get(&self.current).and_then(Node::parent_id),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(Node::Element(node)) = live.nodes.get_mut(id) {
                    node.attributes.insert("data-theme".into(), mode.clone());
                }
            }
        }
        if let Some(Node::Element(root)) = live.nodes.get_mut(&self.current) {
            self.device.apply(root);
        }
        live
    }

    fn viewport(&self, ed: &Editor) -> (f32, f32) {
        self.device
            .size()
            .or_else(|| {
                let layout = &ed.layout;
                let [_, _, w, h] = layout.boxes[*layout.by_node.get(&self.current)?].rect;
                (w > 0.0 && h > 0.0).then_some((w, h))
            })
            .unwrap_or_else(|| sheet_render::page_box(&ed.doc, &ed.page))
    }

    /// Refresh the authored cascade and layout after input or a saved design update.
    fn refresh(&mut self, ed: &Editor, clock: f64) {
        let doc = self.runtime_doc(&ed.doc);
        let state = self.state();
        let viewport = self.viewport(ed);
        let partial = sheet_render::relayout_root_live(
            &doc,
            &ed.page,
            &ed.images,
            &ed.styled,
            &ed.layout,
            &self.current,
            viewport,
            state,
        );
        let local = partial.is_some();
        let (styled, layout) = partial.unwrap_or_else(|| {
            sheet_render::lay_out_live_in(&doc, &ed.page, viewport, &ed.images, state)
        });
        let env = sheet_css::Env { viewport };
        let sizes = sheet_render::container_sizes(&styled, &layout);
        let ids = tree_ids(&doc, &self.current)
            .into_iter()
            .filter(|id| doc.element(id).is_some())
            .collect();
        let roots = if local {
            vec![self.current.clone()]
        } else {
            doc.visible_roots(&ed.page)
        };
        let declarations =
            sheet_css::StyledTree::live_declarations(&doc, &roots, env, &sizes, state, &ids);
        for (id, values) in &declarations {
            let previous = self.declarations.get(id);
            let animation_changed = previous.is_none_or(|old| {
                old.iter()
                    .filter(|(key, _)| key.starts_with("animation"))
                    .ne(values
                        .iter()
                        .filter(|(key, _)| key.starts_with("animation")))
            });
            if animation_changed {
                self.animations.remove(id);
                if values.keys().any(|key| key.starts_with("animation"))
                    && let Ok(track) = Playback::new_in(
                        &doc,
                        id,
                        values.clone(),
                        values.clone(),
                        clock,
                        env.viewport,
                    )
                {
                    self.animations.insert(id.clone(), track);
                }
            }
            if let Some(old) = previous
                && old != values
            {
                let mut from = old.clone();
                if let Some(track) = self.transitions.remove(id) {
                    from.extend(track.values_at(clock));
                }
                if let Some(track) = crate::playback::LiveTransition::new(&from, values, clock) {
                    self.transitions.insert(id.clone(), track);
                }
            }
        }
        self.animations
            .retain(|id, _| declarations.contains_key(id));
        self.transitions
            .retain(|id, _| declarations.contains_key(id));
        self.declarations = declarations;
        self.basis = Some((Rc::new(doc), Rc::new(styled), Rc::new(layout)));
        self.revision = ed.revision();
        self.canvas_version = ed.version;
        self.sample(ed, clock);
    }

    fn sample(&mut self, ed: &Editor, clock: f64) {
        let Some((doc, styled, layout)) = &self.basis else {
            return;
        };
        let mut render = (doc.clone(), styled.clone(), layout.clone());
        self.animating = false;
        if !self.animations.is_empty() || !self.transitions.is_empty() {
            let mut next = doc.as_ref().clone();
            let mut changed = false;
            let ids = self
                .animations
                .keys()
                .chain(self.transitions.keys())
                .collect::<HashSet<_>>();
            for id in ids {
                let Some(Node::Element(node)) = next.nodes.get_mut(id) else {
                    continue;
                };
                if let Some(track) = self.animations.get(id) {
                    let (styles, running) = track.sample(clock);
                    self.animating |= running;
                    changed |= !styles.is_empty();
                    node.styles
                        .extend(styles.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))));
                }
                if let Some(track) = self.transitions.get(id) {
                    let values = track.values_at(clock);
                    changed |= !values.is_empty();
                    node.styles.extend(
                        values
                            .into_iter()
                            .map(|(key, value)| (key, format!("{value} !important"))),
                    );
                }
            }
            if changed {
                let viewport = self.viewport(ed);
                let state = self.state();
                let (styled, layout) = sheet_render::relayout_root_live(
                    &next,
                    &ed.page,
                    &ed.images,
                    &ed.styled,
                    &ed.layout,
                    &self.current,
                    viewport,
                    state,
                )
                .unwrap_or_else(|| {
                    sheet_render::lay_out_live_in(&next, &ed.page, viewport, &ed.images, state)
                });
                render = (Rc::new(next), Rc::new(styled), Rc::new(layout));
            }
            self.transitions.retain(|_, track| track.running(clock));
        }
        if !self.scroll.is_empty() {
            fn offset(
                layout: &mut sheet_layout::Layout,
                styled: &sheet_css::StyledTree,
                scroll: &HashMap<NodeId, [f32; 2]>,
                i: usize,
                delta: [f32; 2],
            ) {
                let b = &mut layout.boxes[i];
                b.rect[0] += delta[0];
                b.rect[1] += delta[1];
                let own = (!b.anonymous)
                    .then(|| styled.nodes[b.styled].node_id())
                    .flatten()
                    .and_then(|id| scroll.get(id))
                    .copied()
                    .unwrap_or([0.0; 2]);
                for child in b.children.clone() {
                    offset(
                        layout,
                        styled,
                        scroll,
                        child,
                        [delta[0] - own[0], delta[1] - own[1]],
                    );
                }
            }
            offset(
                Rc::make_mut(&mut render.2),
                &render.1,
                &self.scroll,
                0,
                [0.0, 0.0],
            );
        }
        self.render = Some(render);
    }

    fn actions(
        &self,
        doc: &Document,
        id: Option<&str>,
        trigger: &Trigger,
        bubble: bool,
    ) -> Vec<Action> {
        let ids = if bubble {
            parent_chain(doc, id, &self.current)
        } else {
            id.into_iter().map(str::to_owned).collect()
        };
        ids.iter()
            .flat_map(|id| doc.interactions(id))
            .filter(|item| &item.trigger == trigger)
            .map(|item| item.action)
            .collect()
    }

    fn field(&self, doc: &Document, id: &str) -> Option<String> {
        let e = doc.element(id)?;
        if e.attributes.contains_key("readonly") || e.attributes.contains_key("disabled") {
            return None;
        }
        let text_field = e.tag == "textarea"
            || (e.tag == "input"
                && matches!(
                    e.attributes
                        .get("type")
                        .map(String::as_str)
                        .unwrap_or("text"),
                    "text" | "search" | "email" | "tel" | "url" | "number"
                ));
        if !text_field {
            return None;
        }
        Some(self.attribute(doc, id, "value").unwrap_or_else(|| {
            if e.tag != "textarea" {
                return String::new();
            }
            doc.index()
                .children(id)
                .iter()
                .filter_map(|id| {
                    let Node::Text(node) = doc.nodes.get(id)? else {
                        return None;
                    };
                    Some(node.text.as_str())
                })
                .collect()
        }))
    }

    fn attribute(&self, doc: &Document, id: &str, name: &str) -> Option<String> {
        if let Some(value) = self.attrs.get(id).and_then(|attrs| attrs.get(name)) {
            return value.clone();
        }
        doc.element(id)
            .and_then(|node| node.attributes.get(name))
            .cloned()
    }

    fn set(&mut self, id: NodeId, key: impl Into<String>, value: Option<String>) {
        self.attrs.entry(id).or_default().insert(key.into(), value);
    }

    fn visible_actions(&mut self) -> Vec<Action> {
        let Some((doc, _, layout)) = &self.render else {
            return Vec::new();
        };
        let Some(&frame) = layout.by_node.get(&self.current) else {
            return Vec::new();
        };
        let mut visible = HashSet::new();
        let mut actions = Vec::new();
        let viewport = layout.boxes[frame].rect;
        for id in tree_ids(doc, &self.current) {
            if layout
                .by_node
                .get(&id)
                .is_some_and(|index| intersects(viewport, layout.boxes[*index].rect))
            {
                if !self.visible.contains(&id) {
                    actions.extend(self.actions(doc, Some(&id), &Trigger::ScrollInto, false));
                }
                visible.insert(id);
            }
        }
        self.visible = visible;
        actions
    }

    fn scroll_container(&mut self, at: &str, movement: [f32; 2]) -> bool {
        let Some((doc, styled, layout)) = &self.basis else {
            return false;
        };
        for id in parent_chain(doc, Some(at), &self.current) {
            let Some(&index) = layout.by_node.get(&id) else {
                continue;
            };
            let container = &layout.boxes[index];
            let style = &styled.nodes[container.styled].style;
            let [x, y, w, h] = container.rect;
            let mut extent = [w, h];
            for child in &container.children {
                let [cx, cy, cw, ch] = layout.boxes[*child].rect;
                extent[0] = extent[0].max(cx + cw - x);
                extent[1] = extent[1].max(cy + ch - y);
            }
            let before = self.scroll.get(&id).copied().unwrap_or([0.0; 2]);
            let mut after = before;
            for (axis, overflow) in [style.overflow_x, style.overflow_y].into_iter().enumerate() {
                if matches!(overflow, Overflow::Scroll) {
                    after[axis] = (before[axis] + movement[axis])
                        .clamp(0.0, (extent[axis] - [w, h][axis]).max(0.0));
                }
            }
            if after != before {
                self.scroll.insert(id, after);
                return true;
            }
        }
        false
    }
}

impl Editor {
    fn show_prototype(&mut self, play: Box<Prototype>) {
        self.prototype = Some(play);
        self.sync_preview_scenes();
    }

    pub(crate) fn play_frame(&self) -> Option<NodeId> {
        self.selected
            .as_deref()
            .and_then(|id| frame_for(&self.doc, id))
    }

    pub(crate) fn start_prototype(&mut self, frame: NodeId, clock: f64) {
        if !self.gesture.is_idle() || self.scrub.is_some() {
            return;
        }
        self.stop_motion();
        let mut play = Prototype::new(self, frame);
        play.reset_frame(&self.doc, clock);
        play.refresh(self, clock);
        let current = play.current.clone();
        self.prototype = Some(Box::new(play));
        self.play_scene_clips(Some(current));
        self.canvas_gen += 1;
    }

    pub(crate) fn stop_prototype(&mut self) {
        if let Some(play) = self.prototype.take() {
            self.play_scene_clips(None);
            self.reset_play_scene_orbits();
            let (page, selection, pan, zoom) = play.original;
            if page != self.page {
                self.set_page(page);
                self.fitted = true;
            }
            self.select(selection.filter(|id| self.doc.nodes.contains_key(id)));
            self.set_camera(pan, zoom);
            self.canvas_gen += 1;
        }
    }

    pub(crate) fn restart_prototype(&mut self, clock: f64) {
        if let Some((entry, device)) = self
            .prototype
            .as_ref()
            .map(|play| (play.entry.clone(), play.device))
        {
            self.stop_prototype();
            self.start_prototype(entry, clock);
            if device != PreviewDevice::Frame {
                self.set_prototype_device(device, clock);
            }
        }
    }

    fn set_prototype_device(&mut self, device: PreviewDevice, clock: f64) {
        let Some(mut play) = self.prototype.take() else {
            return;
        };
        if play.device != device {
            play.device = device;
            play.scroll.clear();
            play.refresh(self, clock);
            if let Some((_, _, layout)) = &play.render
                && let Some(&index) = layout.by_node.get(&play.current)
            {
                let [x, y, w, h] = layout.boxes[index].rect;
                let zx = (self.viewport[2] - 80.0).max(64.0) / w.max(1.0);
                let zy = (self.viewport[3] - 100.0).max(64.0) / h.max(1.0);
                let zoom = self.zoom.min(zx).min(zy);
                self.set_camera(
                    [
                        (self.viewport[2] - w * zoom) * 0.5 - x * zoom,
                        (self.viewport[3] - h * zoom) * 0.5 - y * zoom,
                    ],
                    zoom,
                );
            }
            self.canvas_gen += 1;
        }
        play.device_picker = false;
        self.show_prototype(play);
    }

    fn play_hit(&self, play: &Prototype, point: [f32; 2]) -> Option<NodeId> {
        let (_, styled, layout) = play.render.as_ref()?;
        let index = *layout.by_node.get(&play.current)?;
        Self::hit_layout(styled, layout, index, point, true)
    }

    fn play_actions(
        &mut self,
        play: &mut Prototype,
        actions: Vec<Action>,
        clock: f64,
        mut tx: Option<&mut Tx>,
    ) {
        for action in actions.into_iter().take(256) {
            match action {
                Action::Navigate { frame, transition } => {
                    if frame != play.current {
                        self.navigate_prototype(play, &frame, transition, clock);
                    }
                }
                Action::Back => {
                    if let Some(frame) = play.trail.pop() {
                        let count = play.trail.len();
                        self.navigate_prototype(play, &frame, Transition::Instant, clock);
                        play.trail.truncate(count);
                    }
                }
                Action::SetAttribute {
                    target,
                    name,
                    value,
                } => play.set(target, name.to_ascii_lowercase(), value),
                Action::SetVariant {
                    instance,
                    prop,
                    value,
                } => {
                    play.set(
                        instance,
                        sheet_model::components::data_attribute(&prop),
                        Some(value),
                    );
                }
                Action::ToggleClass { target, class } => {
                    let old = play
                        .attribute(&self.doc, &target, "class")
                        .unwrap_or_default();
                    let mut names = old.split_ascii_whitespace().collect::<Vec<_>>();
                    if names.contains(&class.as_str()) {
                        names.retain(|name| *name != class);
                    } else {
                        names.push(&class);
                    }
                    play.set(target, "class", Some(names.join(" ")));
                }
                Action::SetVariableMode { mode } => play.mode = Some(mode),
                Action::PlayAnimation { target, name } => {
                    play.declarations.remove(&target);
                    play.animation_names.insert(target, name);
                }
                Action::OpenUrl { url } if web_url(&url) => {
                    if let Some(tx) = tx.as_deref_mut()
                        && let Err(error) = tx.open_url(&url)
                    {
                        self.status = Some(error.to_string());
                    }
                }
                Action::OpenUrl { .. } => {}
                Action::ScrollTo { target } => {
                    if let Some((_, _, layout)) = play.render.as_ref()
                        && let (Some(&at), Some(&frame)) = (
                            layout.by_node.get(&target),
                            layout.by_node.get(&play.current),
                        )
                    {
                        let [x, y, ..] = layout.boxes[at].rect;
                        let [fx, fy, ..] = layout.boxes[frame].rect;
                        play.scroll_container(&target, [x - fx, y - fy]);
                    }
                }
            }
        }
    }

    fn navigate_prototype(
        &mut self,
        play: &mut Prototype,
        to: &str,
        transition: Transition,
        clock: f64,
    ) -> bool {
        if frame_for(&self.doc, to).as_deref() != Some(to) {
            return false;
        }
        let page = sheet_render::page_of(&self.doc, to);
        let same_page = page == self.page;
        if !same_page {
            self.set_page(page);
            self.fitted = true;
        }
        let Some([x, y, w, h]) = self.displayed_rect(to) else {
            return false;
        };
        let (w, h) = play.device.size().unwrap_or((w, h));
        let dest = [
            (self.viewport[2] - w * self.zoom) * 0.5 - x * self.zoom,
            (self.viewport[3] - h * self.zoom) * 0.5 - y * self.zoom,
        ];
        play.trail
            .push(std::mem::replace(&mut play.current, to.into()));
        play.reset_frame(&self.doc, clock);
        self.play_scene_clips(Some(play.current.clone()));
        if same_page && matches!(transition, Transition::Slide | Transition::Push) {
            play.camera = Some(Camera {
                from: self.pan,
                to: dest,
                start: clock,
            });
        } else {
            self.set_camera(dest, self.zoom);
            play.camera = None;
        }
        true
    }

    fn play_focus(
        &mut self,
        play: &mut Prototype,
        id: Option<NodeId>,
        keyboard: bool,
        tx: &mut Tx,
    ) {
        if play.focused == id && play.key_focus == keyboard {
            return;
        }
        let mut actions = play.actions(&self.doc, play.focused.as_deref(), &Trigger::Blur, false);
        actions.extend(play.actions(&self.doc, id.as_deref(), &Trigger::Focus, false));
        play.focused = id;
        play.key_focus = keyboard;
        self.play_actions(play, actions, tx.clock(), None);
    }

    pub(crate) fn prototype_hover(&mut self, point: Option<[f32; 2]>, tx: &mut Tx) {
        let Some(mut play) = self.prototype.take() else {
            return;
        };
        let hit = point.and_then(|point| self.play_hit(&play, point));
        if hit != play.hovered {
            let previous = parent_chain(&self.doc, play.hovered.as_deref(), &play.current);
            let next = parent_chain(&self.doc, hit.as_deref(), &play.current);
            let mut actions = Vec::new();
            for id in previous.iter().filter(|id| !next.contains(id)) {
                actions.extend(play.actions(&self.doc, Some(id), &Trigger::HoverOut, false));
            }
            for id in next.iter().rev().filter(|id| !previous.contains(id)) {
                actions.extend(play.actions(&self.doc, Some(id), &Trigger::HoverIn, false));
            }
            play.hovered = hit;
            self.play_actions(&mut play, actions, tx.clock(), None);
            play.refresh(self, tx.clock());
            self.canvas_gen += 1;
        } else {
            tx.live_only();
        }
        self.show_prototype(play);
    }

    pub(crate) fn prototype_drag(&mut self, point: [f32; 2], drag: &Drag, tx: &mut Tx) {
        if drag.phase == Phase::Move {
            if let Some(play) = &mut self.prototype
                && let Some((id, [yaw, pitch])) = &play.orbit_drag
                && drag.dx.hypot(drag.dy) > 4.0
            {
                let orbit = [
                    (yaw - drag.dx * 0.35 + 180.0).rem_euclid(360.0) - 180.0,
                    (pitch - drag.dy * 0.35).clamp(-89.0, 89.0),
                ];
                let id = id.clone();
                play.scene_orbits.insert(id.clone(), orbit);
                self.set_play_scene_orbit(&id, orbit);
                tx.live_only();
                return;
            }
            self.prototype_hover(Some(point), tx);
            return;
        }
        let Some(mut play) = self.prototype.take() else {
            return;
        };
        let mut hit = self.play_hit(&play, point);
        if matches!(
            hit.as_deref().and_then(|id| self.doc.nodes.get(id)),
            Some(Node::Text(_))
        ) {
            hit = hit
                .as_deref()
                .and_then(|id| self.doc.nodes.get(id))
                .and_then(Node::parent_id)
                .map(str::to_owned);
        }
        if drag.cancelled() {
            play.active = None;
            play.orbit_drag = None;
            play.refresh(self, tx.clock());
            self.show_prototype(play);
            self.finish_play_scene_orbit();
            self.canvas_gen += 1;
            return;
        }
        let kind = if drag.phase == Phase::Down {
            Trigger::Press
        } else {
            Trigger::Release
        };
        let mut actions = play.actions(&self.doc, hit.as_deref(), &kind, true);
        if drag.phase == Phase::Down {
            tx.blur();
            play.active = hit.clone();
            play.orbit_drag = parent_chain(&self.doc, hit.as_deref(), &play.current)
                .into_iter()
                .find_map(|id| {
                    let mut scene = sheet_3d::Asset::of(self.doc.nodes.get(&id))?;
                    if let Some((_, styled, _)) = &play.render
                        && let Some(&index) = styled.by_id.get(&id)
                    {
                        scene.apply_camera_css(styled.nodes[index].style.scene_camera);
                    }
                    let orbit = play
                        .scene_orbits
                        .get(&id)
                        .copied()
                        .unwrap_or(scene.params.camera.orbit);
                    Some((id, orbit))
                });
            let focus = parent_chain(&self.doc, hit.as_deref(), &play.current)
                .into_iter()
                .find(|id| focusable(&self.doc, id));
            self.play_focus(&mut play, focus, false, tx);
        } else {
            let same = hit.is_some() && play.active == hit;
            play.active = None;
            play.orbit_drag = None;
            if same && drag.dx.hypot(drag.dy) <= 6.0 {
                let click = play.actions(&self.doc, hit.as_deref(), &Trigger::Click, true);
                if click.is_empty() {
                    if let Some(id) = hit.as_deref() {
                        self.activate_control(&mut play, id, tx);
                        if !parent_chain(&self.doc, Some(id), &play.current)
                            .iter()
                            .any(|id| focusable(&self.doc, id))
                        {
                            let timeout = Duration::from_millis(580);
                            play.hotspots_until = Some(tx.clock() + timeout.as_secs_f64());
                            tx.wake_after(timeout);
                        }
                    }
                }
                actions.extend(click);
            }
        }
        self.play_actions(&mut play, actions, tx.clock(), Some(tx));
        play.refresh(self, tx.clock());
        self.show_prototype(play);
        if drag.phase == Phase::Up {
            self.finish_play_scene_orbit();
        }
        self.canvas_gen += 1;
    }

    fn activate_control(&self, play: &mut Prototype, hit: &str, tx: &mut Tx) {
        for id in parent_chain(&self.doc, Some(hit), &play.current) {
            let Some(node) = self.doc.element(&id) else {
                continue;
            };
            if node.attributes.contains_key("disabled") {
                return;
            }
            if node.tag == "input"
                && matches!(
                    node.attributes.get("type").map(String::as_str),
                    Some("checkbox" | "radio")
                )
            {
                let checked = play.attribute(&self.doc, &id, "checked").is_some();
                if node
                    .attributes
                    .get("type")
                    .is_some_and(|kind| kind == "radio")
                {
                    if let Some(name) = node.attributes.get("name") {
                        for other in tree_ids(&self.doc, &play.current) {
                            if self.doc.element(&other).is_some_and(|e| {
                                e.tag == "input"
                                    && e.attributes.get("type").is_some_and(|t| t == "radio")
                                    && e.attributes.get("name") == Some(name)
                            }) {
                                play.set(other, "checked", None);
                            }
                        }
                    }
                    play.set(id, "checked", Some(String::new()));
                } else {
                    play.set(id, "checked", (!checked).then(String::new));
                }
                return;
            }
            if node.tag == "a"
                && let Some(url) = node.attributes.get("href").filter(|url| web_url(url))
            {
                let _ = tx.open_url(url);
                return;
            }
        }
    }

    pub(crate) fn prototype_wheel(&mut self, at: [f32; 2], movement: [f32; 2], clock: f64) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        let changed = self
            .play_hit(&play, at)
            .is_some_and(|hit| play.scroll_container(&hit, movement));
        if changed {
            play.sample(self, clock);
            let actions = play.visible_actions();
            if !actions.is_empty() {
                self.play_actions(&mut play, actions, clock, None);
                play.refresh(self, clock);
            }
            self.canvas_gen += 1;
        }
        self.show_prototype(play);
        changed
    }

    pub(crate) fn prototype_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        if event.key == Key::Escape {
            self.prototype = Some(play);
            self.stop_prototype();
            return true;
        }
        if event.key == Key::Tab {
            let ids = tree_ids(&self.doc, &play.current)
                .into_iter()
                .filter(|id| {
                    focusable(&self.doc, id)
                        && play
                            .render
                            .as_ref()
                            .is_some_and(|(_, _, layout)| layout.by_node.contains_key(id))
                })
                .collect::<Vec<_>>();
            let current = play
                .focused
                .as_ref()
                .and_then(|id| ids.iter().position(|item| item == id));
            let next = if ids.is_empty() {
                None
            } else if event.mods.shift {
                Some(current.map_or(ids.len() - 1, |i| (i + ids.len() - 1) % ids.len()))
            } else {
                Some(current.map_or(0, |i| (i + 1) % ids.len()))
            };
            self.play_focus(&mut play, next.and_then(|i| ids.get(i)).cloned(), true, tx);
        } else if let Some(id) = play.focused.clone() {
            let named = match &event.key {
                Key::Text(text) => text.as_str(),
                Key::Enter => "Enter",
                Key::Backspace => "Backspace",
                Key::Delete => "Delete",
                Key::Left => "ArrowLeft",
                Key::Right => "ArrowRight",
                Key::Up => "ArrowUp",
                Key::Down => "ArrowDown",
                Key::Home => "Home",
                Key::End => "End",
                _ => "",
            };
            let mut actions = play.actions(
                &self.doc,
                Some(&id),
                &Trigger::KeyDown { key: named.into() },
                true,
            );
            if let Some(value) = play.field(&self.doc, &id) {
                let multiline = self.doc.element(&id).is_some_and(|e| e.tag == "textarea");
                let edit = play.fields.entry(id.clone()).or_insert_with(|| {
                    let mut edit = rune::TextEdit::new(&value);
                    edit.set_single_line(!multiline);
                    edit.set_return_inserts_newline(multiline);
                    edit
                });
                if edit.text != value {
                    edit.replace_text(&value);
                }
                if edit.text.len() < 64 * 1024 || !matches!(event.key, Key::Text(_)) {
                    edit.key(event, None);
                }
                let text = edit.text.clone();
                play.set(id, "value", Some(text));
            } else if named == "Enter" || named == " " {
                let click = play.actions(&self.doc, Some(&id), &Trigger::Click, true);
                if click.is_empty() {
                    self.activate_control(&mut play, &id, tx);
                }
                actions.extend(click);
            }
            self.play_actions(&mut play, actions, tx.clock(), Some(tx));
        }
        play.refresh(self, tx.clock());
        self.show_prototype(play);
        self.canvas_gen += 1;
        true
    }

    pub(crate) fn step_prototype(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        if frame_for(&self.doc, &play.current).as_deref() != Some(play.current.as_str()) {
            self.prototype = Some(play);
            self.stop_prototype();
            return true;
        }
        let mut changed = false;
        if let Some(until) = play.hotspots_until {
            if until <= clock {
                play.hotspots_until = None;
                changed = true;
            } else {
                tx.wake_after(Duration::from_secs_f64(until - clock));
            }
        }
        if let Some(camera) = &play.camera {
            let p = ((clock - camera.start) / 0.22).clamp(0.0, 1.0) as f32;
            let t = 1.0 - (1.0 - p).powi(3);
            self.set_camera(
                [
                    camera.from[0] + (camera.to[0] - camera.from[0]) * t,
                    camera.from[1] + (camera.to[1] - camera.from[1]) * t,
                ],
                self.zoom,
            );
            if p == 1.0 {
                play.camera = None;
            } else {
                tx.wake_after(Duration::ZERO);
            }
            changed = true;
        }
        let mut actions = play.visible_actions();
        play.timers.retain(|(at, action)| {
            if *at <= clock {
                actions.push(action.clone());
                false
            } else {
                tx.wake_after(Duration::from_secs_f64(*at - clock));
                true
            }
        });
        let rebuild = !actions.is_empty()
            || play.revision != self.revision()
            || play.canvas_version != self.version;
        if !actions.is_empty() {
            self.play_actions(&mut play, actions, clock, None);
        }
        if rebuild {
            play.refresh(self, clock);
            changed = true;
        } else if !play.transitions.is_empty() || play.animating {
            play.sample(self, clock);
            changed = true;
        }
        if !play.transitions.is_empty() || play.animating {
            tx.wake_after(Duration::ZERO);
        }
        if changed {
            self.canvas_gen += 1;
            self.show_prototype(play);
        } else {
            self.prototype = Some(play);
        }
        changed
    }
}

#[derive(Clone, Copy)]
enum BrowserPlay {
    Html,
    React,
    Compare,
}

impl App {
    fn prototype_browser(&mut self, frame: &str, mode: BrowserPlay, tx: &mut Tx) {
        let result = (|| {
            let ed = self
                .editor()
                .ok_or_else(|| "Open a design to play it.".to_owned())?;
            let addr = self
                .server
                .as_ref()
                .map_err(|e| format!("The preview server is unavailable. {e}"))?;
            let dir = self
                .prefs_file
                .as_deref()
                .and_then(std::path::Path::parent)
                .ok_or_else(|| "Save the design to open its browser preview.".to_owned())?;
            let mut url = sheet_server::play::url(
                *addr,
                dir,
                &ed.design.id,
                ed.branch.as_ref().map(|draft| draft.id.as_str()),
                frame,
            )?;
            url.push_str(match mode {
                BrowserPlay::Html => "",
                BrowserPlay::React => "/react",
                BrowserPlay::Compare => "/compare",
            });
            if let Some(play) = &ed.prototype {
                url.push_str("?device=");
                url.push_str(play.device.key());
            }
            tx.open_url(&url).map_err(|error| error.to_string())
        })();
        if let Err(error) = result
            && let Some(ed) = self.editor_mut()
        {
            ed.status = Some(error);
        }
    }
}

fn clipped_rect(rect: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let left = rect[0].max(clip[0]);
    let top = rect[1].max(clip[1]);
    let right = (rect[0] + rect[2]).min(clip[0] + clip[2]);
    let bottom = (rect[1] + rect[3]).min(clip[1] + clip[3]);
    (left < right && top < bottom).then_some([left, top, right - left, bottom - top])
}

pub(crate) fn outline(t: &crate::theme::Theme, ed: &Editor, mut layer: rune::El) -> rune::El {
    use crate::theme::ty;
    use crate::widgets::label;
    use rune::{el, row};
    let Some(id) = ed
        .prototype
        .as_ref()
        .map(|play| play.current.clone())
        .or_else(|| ed.play_frame())
    else {
        return layer;
    };
    let Some(frame @ [x, y, w, h]) = ed.displayed_rect(&id) else {
        return layer;
    };
    let [x, y, w, h] = [x * ed.zoom, y * ed.zoom, w * ed.zoom, h * ed.zoom];
    let outset = ed
        .doc
        .nodes
        .get(&id)
        .and_then(sheet_model::frames::DeviceFrame::of)
        .map_or(0.0, |device| device.outset as f32 * ed.zoom);
    let top = y - 35.0 - outset;
    let control = |caption: &str, key: &str| {
        label(caption, ty::XS, t.ink)
            .key(key.to_owned())
            .px(6.0)
            .focusable(true)
    };
    let browser = |caption: &str, key: &str, mode: BrowserPlay, help: &str| {
        let frame = id.clone();
        control(caption, key)
            .help(help.to_owned())
            .on_press_tx(move |s: &mut App, tx| {
                s.prototype_browser(&frame, mode, tx);
            })
    };
    let dock = row()
        .key("play-controls")
        .absolute(x, top)
        .h(29.0)
        .gap(2.0)
        .px(4.0)
        .items_center()
        .radius(8.0)
        .fill(t.float)
        .border(1.0, t.line);
    if let Some(play) = &ed.prototype {
        layer = layer.child(
            el().key("playing-outline")
                .absolute(x, y)
                .size(w, h)
                .border(1.5, t.selection),
        );
        if play.hotspots || play.hotspots_until.is_some() {
            for hotspot in tree_ids(&ed.doc, &id)
                .into_iter()
                .filter(|id| focusable(&ed.doc, id))
            {
                if let Some([x, y, w, h]) = ed
                    .displayed_rect(&hotspot)
                    .and_then(|rect| clipped_rect(rect, frame))
                {
                    layer = layer.child(
                        el().absolute(x * ed.zoom, y * ed.zoom)
                            .size(w * ed.zoom, h * ed.zoom)
                            .border(2.0, t.selection),
                    );
                }
            }
        }
        layer = layer.child(
            dock.child(
                control("Restart", "prototype/restart").on_press_tx(|s: &mut App, tx| {
                    if let Some(ed) = s.editor_mut() {
                        ed.restart_prototype(tx.clock());
                    }
                }),
            )
            .child(
                control("Hotspots", "prototype/hotspots")
                    .color(if play.hotspots { t.selection } else { t.ink })
                    .on_press(|s: &mut App| {
                        if let Some(play) = s.editor_mut().and_then(|ed| ed.prototype.as_mut()) {
                            play.hotspots = !play.hotspots;
                        }
                    }),
            )
            .child(control("Stop", "prototype/stop").on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.stop_prototype();
                }
            }))
            .child(
                control(play.device.label(), "prototype/device")
                    .help("Choose a preview viewport")
                    .on_press_tx(|s: &mut App, tx| {
                        if let Some(play) = s.editor_mut().and_then(|ed| ed.prototype.as_mut()) {
                            play.device_picker = !play.device_picker;
                            if play.device_picker {
                                tx.focus(format!("prototype/device/{}", play.device.key()), true);
                            }
                        }
                    }),
            )
            .child(browser(
                "Browser",
                "prototype/browser",
                BrowserPlay::Html,
                "Open live browser Play",
            ))
            .child(browser(
                "Compare",
                "prototype/compare",
                BrowserPlay::Compare,
                "Compare with a native capture at the same size",
            )),
        );
        if play.device_picker {
            let mut picker = row()
                .key("prototype/device-picker")
                .absolute(x, top - 34.0)
                .h(29.0)
                .gap(2.0)
                .px(4.0)
                .items_center()
                .radius(8.0)
                .fill(t.float)
                .border(1.0, t.line);
            for device in PreviewDevice::OPTIONS {
                picker = picker.child(
                    control(
                        device.label(),
                        &format!("prototype/device/{}", device.key()),
                    )
                    .color(if device == play.device {
                        t.selection
                    } else {
                        t.ink
                    })
                    .on_press_tx(move |s: &mut App, tx| {
                        if let Some(ed) = s.editor_mut() {
                            ed.set_prototype_device(device, tx.clock());
                        }
                    }),
                );
            }
            layer = layer.child(picker);
        }
        layer
    } else if ed.gesture.is_idle() && ed.canvas_text.is_none() {
        let device_frame = id.clone();
        let html = browser(
            "Browser",
            "prototype/browser",
            BrowserPlay::Html,
            "Open live browser Play",
        );
        let react = browser(
            "React",
            "prototype/react",
            BrowserPlay::React,
            "Run the frame in React",
        );
        let compare = browser(
            "Compare",
            "prototype/compare",
            BrowserPlay::Compare,
            "Compare with a native capture at the same size",
        );
        layer.child(
            dock.child(
                control("Play", "prototype/play")
                    .help("Play frame · ⌘↩")
                    .on_press_tx(move |s: &mut App, tx| {
                        s.with_editor(|ed, db| {
                            ed.commit_canvas_text(db);
                            ed.start_prototype(id.clone(), tx.clock());
                        });
                    }),
            )
            .child(html)
            .child(react)
            .child(compare)
            .child(
                control("Device", "prototype/device")
                    .help("Choose a preview viewport")
                    .on_press_tx(move |s: &mut App, tx| {
                        s.with_editor(|ed, db| {
                            ed.commit_canvas_text(db);
                            ed.start_prototype(device_frame.clone(), tx.clock());
                            if let Some(play) = &mut ed.prototype {
                                play.device_picker = true;
                            }
                        });
                        tx.focus("prototype/device/frame", true);
                    }),
            ),
        )
    } else {
        layer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_size_changes_the_live_frame_and_media_queries_without_saving() {
        let mut app = App::init_at(":memory:".into(), true);
        let design = app
            .db
            .as_ref()
            .expect("database")
            .create("Responsive Play")
            .expect("design")
            .id;
        app.open(&design);
        app.with_editor(|ed, db| {
            ed.viewport = [0.0, 0.0, 1100.0, 800.0];
            ed.add_frame(db, 960.0, 600.0, "Responsive frame");
            let frame = ed.selected.clone().expect("frame selection");
            assert!(ed.paste_html(db, "<style>.probe{opacity:.8}@media(max-width: 500px){.probe{opacity:.4}}</style><button class='probe'>Continue</button>"));
            let button = ed.index.children(&frame)[0].clone();
            let saved = ed.doc.clone();
            let revision = ed.revision();
            ed.select(Some(frame.clone()));
            ed.start_prototype(frame.clone(), 0.0);
            let sample = |ed: &Editor| {
                let (_, styled, layout) = ed.prototype.as_ref().and_then(|play| play.render.as_ref()).expect("preview layout");
                (layout.boxes[layout.by_node[&frame]].rect[2], styled.nodes[styled.by_id[&button]].style.opacity)
            };
            assert_eq!(sample(ed), (960.0, 0.8));
            ed.set_prototype_device(PreviewDevice::Phone, 0.1);
            assert_eq!(sample(ed), (402.0, 0.4));
            ed.restart_prototype(0.2);
            assert_eq!(sample(ed), (402.0, 0.4), "restart keeps the selected device");
            ed.set_prototype_device(PreviewDevice::Desktop, 0.3);
            assert_eq!(sample(ed), (1440.0, 0.8));
            ed.stop_prototype();
            assert_eq!(ed.revision(), revision);
            assert_eq!(ed.doc, saved);
        });
    }
}
