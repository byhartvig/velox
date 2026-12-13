// ---- Split view ---------------------------------------------------------------------------------
//
// A split is a remembered pair of tabs (left, right) shown side by side whenever either of them
// is the active tab. The active tab always lives in `web_viewport` and its partner in
// `split_viewport`; when the right-hand tab is focused the two viewports simply trade places, so
// the panes never jump. The gap between them is a draggable divider (`split_ratio` is the width
// share of the left pane).

const SPLIT_GAP: CGFloat = 8.0;
const SPLIT_MIN_PANE: CGFloat = 260.0;

/// Divider dragged to window x (`None` = double-click: back to 50/50).
pub fn on_split_divider(x: Option<CGFloat>) {
    with_controller(|c| {
        let (full, _) = c.content_frames(c.side_open);
        match x {
            Some(x) => {
                let avail = (full.size.width - SPLIT_GAP).max(1.0);
                c.split_ratio = ((x - full.origin.x - SPLIT_GAP / 2.0) / avail).clamp(0.0, 1.0);
                c.layout_split_panes();
            }
            None => {
                c.split_ratio = 0.5;
                c.animate_split_layout(0.3);
            }
        }
    });
}

pub fn on_split_divider_end() {
    with_controller(|c| { c.layout_content(); c.persist_session(); });
}

impl BrowserController {
    /// The pair member shown next to `tab_id`, if `tab_id` is part of the split.
    fn split_partner_of(&self, tab_id: &str) -> Option<String> {
        let (l, r) = self.split_pair.as_ref()?;
        if l == tab_id {
            Some(r.clone())
        } else if r == tab_id {
            Some(l.clone())
        } else {
            None
        }
    }

    fn split_contains(&self, tab_id: &str) -> bool {
        self.split_pair.as_ref().is_some_and(|(l, r)| l == tab_id || r == tab_id)
    }

    /// Opens `tab_id` next to the active tab (active stays on the left).
    fn open_split(&mut self, tab_id: &str) {
        let Some(active) = self.active_tab_id.clone() else { return };
        self.open_split_pair(&active, tab_id);
    }

    /// Shows `left` and `right` side by side and focuses `left`.
    fn open_split_pair(&mut self, left: &str, right: &str) {
        if left == right || !self.tabs.iter().any(|t| t.id == left) || !self.tabs.iter().any(|t| t.id == right) {
            return;
        }
        self.reattach_window(left);
        self.reattach_window(right);
        let was_visible = self.split_tab_id.is_some();
        self.detach_split_partner();
        self.split_pair = Some((left.to_string(), right.to_string()));
        self.split_ratio = 0.5;
        if self.active_tab_id.as_deref() == Some(left) {
            self.sync_split();
            self.rebuild_tab_strip();
        } else {
            self.activate_tab(left);
        }
        self.persist_session();
        if !was_visible {
            self.animate_split_in();
        }
    }

    fn close_split(&mut self) {
        self.split_pair = None;
        self.persist_session();
        let Some(id) = self.split_tab_id.take() else {
            self.split_viewport.setHidden(true);
            self.split_divider.setHidden(true);
            return;
        };
        let partner = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.web_view.clone());
        self.split_divider.setHidden(true);
        if let Some(b) = self.web_viewport.layer() {
            b.setBorderWidth(0.0);
        }
        // The partner fades out while the active page grows back to full width.
        let (full, _) = self.content_frames(self.side_open);
        let sv = self.split_viewport.clone();
        let wv = self.web_viewport.clone();
        let exit = sv.frame();
        let exit = CGRect::new(CGPoint::new(exit.origin.x + 24.0, exit.origin.y), exit.size);
        anim::animate_spring(
            0.3,
            move || {
                wv.animator().setFrame(full);
                sv.animator().setFrame(exit);
                sv.animator().setAlphaValue(0.0);
            },
            Some(Box::new(move || {
                with_controller(|c| {
                    if c.split_tab_id.is_none() {
                        if let Some(ref p) = partner {
                            if unsafe { p.superview() }.is_some_and(|s| std::ptr::eq(&*s, &*c.split_viewport)) {
                                p.removeFromSuperview();
                            }
                        }
                        c.split_viewport.setHidden(true);
                        c.split_viewport.setAlphaValue(1.0);
                    }
                    c.layout_content();
                });
            })),
        );
        self.rebuild_tab_strip();
    }

    /// Takes the currently shown partner page out of the right-hand viewport.
    fn detach_split_partner(&mut self) {
        let Some(old) = self.split_tab_id.take() else { return };
        if self.active_tab_id.as_deref() == Some(old.as_str()) {
            return;
        }
        if let Some(wv) = self.tabs.iter().find(|t| t.id == old).and_then(|t| t.web_view.clone()) {
            if unsafe { wv.superview() }.is_some_and(|s| std::ptr::eq(&*s, &*self.split_viewport)) {
                wv.removeFromSuperview();
            }
        }
    }

    /// Shows or hides the partner pane to match the active tab.
    fn sync_split(&mut self) {
        let partner = self.active_tab_id.clone().and_then(|a| self.split_partner_of(&a));
        if self.split_tab_id != partner {
            self.detach_split_partner();
        }
        match partner {
            Some(p) => {
                if let Some(wv) = self.ensure_tab_awake(&p) {
                    if !unsafe { wv.superview() }.is_some_and(|s| std::ptr::eq(&*s, &*self.split_viewport)) {
                        wv.removeFromSuperview();
                        self.split_viewport.addSubview(&wv);
                    }
                    wv.setHidden(false);
                    wv.setAutoresizingMask(
                        objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                            | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
                    );
                }
                self.split_tab_id = Some(p);
                self.split_viewport.setAlphaValue(1.0);
                self.split_viewport.setHidden(false);
            }
            None => {
                self.split_viewport.setHidden(true);
                self.split_divider.setHidden(true);
                if let Some(b) = self.web_viewport.layer() {
                    b.setBorderWidth(0.0);
                }
            }
        }
        self.layout_content();
    }

    /// (left pane, right pane, divider) for the visible split inside `full`.
    fn split_frames(&self, full: CGRect) -> Option<(CGRect, CGRect, CGRect)> {
        self.split_tab_id.as_ref()?;
        let avail = (full.size.width - SPLIT_GAP).max(2.0);
        let min = SPLIT_MIN_PANE.min(avail / 2.0);
        let lw = (avail * self.split_ratio).round().clamp(min, avail - min);
        let (x, y, h) = (full.origin.x, full.origin.y, full.size.height);
        Some((
            CGRect::new(CGPoint::new(x, y), CGSize::new(lw, h)),
            CGRect::new(CGPoint::new(x + lw + SPLIT_GAP, y), CGSize::new(avail - lw, h)),
            CGRect::new(CGPoint::new(x + lw, y), CGSize::new(SPLIT_GAP, h)),
        ))
    }

    /// (active pane, partner pane, divider): the focused tab keeps its side of the split.
    fn split_layout(&self, full: CGRect) -> Option<(CGRect, CGRect, CGRect)> {
        let (left, right, divider) = self.split_frames(full)?;
        let active_is_right = matches!((&self.split_pair, &self.active_tab_id), (Some((_, r)), Some(a)) if r == a);
        Some(if active_is_right { (right, left, divider) } else { (left, right, divider) })
    }

    /// Places the split panes inside `full`; returns the frame for the active page.
    fn layout_split(&mut self, full: CGRect, glass: bool) -> CGRect {
        let Some((mine, other, divider)) = self.split_layout(full) else {
            self.split_divider.setHidden(true);
            return full;
        };
        self.split_viewport.setFrame(other);
        theme::style_view_layer(&self.split_viewport, Some(&self.palette.window_bg), None, if glass { 10.0 } else { 0.0 });
        if let Some(wv) = self.split_tab_id.as_ref().and_then(|id| self.tabs.iter().find(|t| &t.id == id)).and_then(|t| t.web_view.clone()) {
            wv.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), other.size));
        }
        self.split_divider.set_colors(&self.palette.text_secondary);
        self.split_divider.set_frame_and_pill(divider);
        self.split_divider.setHidden(false);
        mine
    }

    /// Cheap relayout while the divider is dragged: only the two panes and the divider move.
    fn layout_split_panes(&mut self) {
        let (full, _) = self.content_frames(self.side_open);
        let glass = self.config.appearance.liquid_glass && !self.zen;
        let mine = self.layout_split(full, glass);
        self.web_viewport.setFrame(mine);
        self.style_split_focus();
    }

    /// A quiet accent ring marks which pane has focus.
    fn style_split_focus(&self) {
        let Some(layer) = self.web_viewport.layer() else { return };
        if self.split_tab_id.is_some() {
            let ring = self.palette.accent.colorWithAlphaComponent(0.5).CGColor();
            layer.setBorderColor(Some(&ring));
            layer.setBorderWidth(1.5);
        } else {
            layer.setBorderWidth(0.0);
        }
    }

    fn animate_split_layout(&mut self, duration: f64) {
        let (full, _) = self.content_frames(self.side_open);
        let Some((mine, other, divider)) = self.split_layout(full) else { return };
        let (wv, sv, dv) = (self.web_viewport.clone(), self.split_viewport.clone(), self.split_divider.clone());
        dv.set_frame_and_pill(divider);
        anim::animate_spring(
            duration,
            move || {
                wv.animator().setFrame(mine);
                sv.animator().setFrame(other);
            },
            Some(Box::new(|| { with_controller(|c| c.layout_content()); })),
        );
    }

    /// The partner pane slides in from the right while the active page makes room.
    fn animate_split_in(&mut self) {
        let (full, _) = self.content_frames(self.side_open);
        let Some((mine, other, _)) = self.split_layout(full) else { return };
        let (wv, sv) = (self.web_viewport.clone(), self.split_viewport.clone());
        wv.setFrame(full);
        sv.setFrame(CGRect::new(CGPoint::new(other.origin.x + 48.0, other.origin.y), other.size));
        sv.setAlphaValue(0.0);
        anim::animate_spring(
            0.42,
            move || {
                wv.animator().setFrame(mine);
                sv.animator().setFrame(other);
                sv.animator().setAlphaValue(1.0);
            },
            Some(Box::new(|| { with_controller(|c| c.layout_content()); })),
        );
    }

    /// A click inside the partner pane focuses that tab (the click still reaches the page).
    fn focus_split_pane_at(&mut self, p: CGPoint) {
        let Some(id) = self.split_tab_id.clone() else { return };
        if self.split_viewport.isHidden() {
            return;
        }
        let f = self.split_viewport.frame();
        if p.x >= f.origin.x && p.x <= f.origin.x + f.size.width && p.y >= f.origin.y && p.y <= f.origin.y + f.size.height {
            self.activate_tab(&id);
        }
    }

    /// The tab chip under a window point while dragging (for "drop on a tab → split").
    fn tab_chip_at(&self, p: CGPoint, except: &str) -> Option<(String, CGRect)> {
        self.tab_title_buttons.iter().find_map(|(id, btn)| {
            if id == except {
                return None;
            }
            let chip = unsafe { btn.superview() }?;
            let r = chip.convertRect_toView(chip.bounds(), None);
            let hit = p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y && p.y <= r.origin.y + r.size.height;
            // A split chip holds two tabs: pick the half under the cursor.
            let br = btn.convertRect_toView(btn.bounds(), None);
            let in_btn = p.x >= br.origin.x - 4.0 && p.x <= br.origin.x + br.size.width + 4.0;
            (hit && (in_btn || !self.split_contains(id))).then(|| (id.clone(), r))
        })
    }

    /// Highlights the tab a dragged tab would split with.
    fn update_tab_drop_target(&mut self, dragged: &str, p: CGPoint) -> bool {
        let target = self.tab_chip_at(p, dragged);
        match (&target, &self.drag_tab_target) {
            (Some((id, _)), Some((cur, _))) if id == cur => return true,
            _ => {}
        }
        if let Some((_, v)) = self.drag_tab_target.take() {
            let keep = v.clone();
            anim::fade_out(&v, 0.12, move || keep.removeFromSuperview());
        }
        let Some((id, rect)) = target else { return false };
        let Some(root) = self.window.contentView() else { return false };
        let ring = NSView::initWithFrame(NSView::alloc(self.mtm), CGRect::new(CGPoint::new(rect.origin.x - 2.0, rect.origin.y - 2.0), CGSize::new(rect.size.width + 4.0, rect.size.height + 4.0)));
        theme::style_view_layer(&ring, Some(&self.palette.accent_soft), Some((&self.palette.accent, 1.5)), 10.0);
        let icon = NSButton::initWithFrame(self.mtm.alloc(), CGRect::new(CGPoint::new(ring.frame().size.width - 24.0, (ring.frame().size.height - 18.0) / 2.0), CGSize::new(18.0, 18.0)));
        icon.setBordered(false);
        icon.setTitle(&NSString::from_str(""));
        icon.setImage(icons::icon("columns-2", 13.0).as_deref());
        icon.setContentTintColor(Some(&self.palette.accent));
        ring.addSubview(&icon);
        match self.drag_ghost.as_ref() {
            Some(g) => root.addSubview_positioned_relativeTo(&ring, objc2_app_kit::NSWindowOrderingMode::Below, Some(g)),
            None => root.addSubview(&ring),
        }
        anim::pop_in(&ring, 0.92, 0.2);
        self.drag_tab_target = Some((id, ring));
        true
    }

    /// Drop on a highlighted tab: that tab goes left, the dragged one right.
    fn finish_tab_drop_target(&mut self, dragged: &str) -> bool {
        let Some((target, ring)) = self.drag_tab_target.take() else { return false };
        let keep = ring.clone();
        anim::fade_out(&ring, 0.16, move || keep.removeFromSuperview());
        self.open_split_pair(&target, dragged);
        true
    }
}

impl BrowserController {
    /// One chip for the two tabs of a split: two halves with a hairline between them, the
    /// focused half lifted, and an × that separates the tabs again (closes nothing).
    fn split_chip(&mut self, left: &str, right: &str, frame: CGRect) -> Retained<NSView> {
        let mtm = self.mtm;
        let active = self.active_tab_id.clone().unwrap_or_default();
        let shown = active == left || active == right;
        let chip = crate::tab_chip::TabChip::new(mtm, frame, shown);
        let h = frame.size.height;
        theme::style_view_layer(&chip, Some(&self.palette.muted_bg), None, 8.0);
        let close_w = 22.0;
        let half = ((frame.size.width - close_w - 6.0) / 2.0).floor();
        let mut first_tag: Option<isize> = None;
        for (i, id) in [left, right].into_iter().enumerate() {
            let tag = self.tab_btn_ids.len() as isize;
            self.tab_btn_ids.push(id.to_string());
            first_tag.get_or_insert(tag);
            let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { continue };
            let focused = shown && active == id;
            let x0 = 2.0 + i as CGFloat * (half + 2.0);
            if focused {
                let lift = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(x0, 2.0), CGSize::new(half, h - 4.0)));
                theme::style_view_layer(&lift, Some(&self.palette.hover_bg), None, 6.0);
                chip.addSubview(&lift);
            }
            let title = if tab.title.trim().is_empty() { short_host_or_title(&tab.url) } else { tab.title.clone() };
            let target: &objc2::runtime::AnyObject = &self.action_target;
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(&NSString::from_str(&title), Some(target), Some(sel!(onSelectTab:)), mtm)
            };
            btn.setTag(tag);
            btn.setBordered(false);
            let color = if focused { &self.palette.text_primary } else { &self.palette.text_secondary };
            let font = if focused { theme::font_medium(12.0) } else { theme::font_regular(12.0) };
            btn.setAttributedTitle(&colored_title(&title, color, &font));
            btn.setAlignment(objc2_app_kit::NSTextAlignment::Left);
            btn.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            btn.setImageHugsTitle(true);
            if let Some(cell) = btn.cell() {
                cell.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
            }
            match self.favicons.get(&host_of(&tab.url)) {
                Some(img) => btn.setImage(Some(img)),
                None => {
                    btn.setImage(icons::icon("globe", 14.0).as_deref());
                    btn.setContentTintColor(Some(&self.palette.text_tertiary));
                }
            }
            if tab.web_view.is_none() {
                btn.setAlphaValue(0.72);
            }
            btn.setToolTip(Some(&NSString::from_str(&title)));
            btn.setFrame(CGRect::new(CGPoint::new(x0 + 6.0, 0.0), CGSize::new(half - 10.0, h)));
            unsafe { btn.setMenu(Some(&self.tab_menu(tag as usize, tab))) };
            chip.addSubview(&btn);
            self.tab_title_buttons.insert(id.to_string(), btn);
        }
        // Hairline between the halves
        let line = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(2.0 + half + 0.5, (h - 12.0) / 2.0), CGSize::new(1.0, 12.0)));
        theme::style_view_layer(&line, Some(&self.palette.divider), None, 0.5);
        chip.addSubview(&line);
        let close = NSButton::initWithFrame(mtm.alloc(), CGRect::new(CGPoint::new(frame.size.width - close_w, (h - 18.0) / 2.0), CGSize::new(18.0, 18.0)));
        close.setTag(first_tag.unwrap_or(0));
        close.setBordered(false);
        close.setTitle(&NSString::from_str(""));
        close.setImage(icons::icon("x", 13.0).as_deref());
        close.setContentTintColor(Some(&self.palette.text_secondary));
        close.setToolTip(Some(&NSString::from_str("Separate tabs")));
        unsafe {
            let target: &objc2::runtime::AnyObject = &self.action_target;
            close.setTarget(Some(target));
            close.setAction(Some(sel!(onSplitToggle:)));
        }
        crate::hover::attach(&close);
        chip.set_close_button(&close);
        chip.addSubview(&close);
        anim::pop_in(&chip, 0.96, 0.22);
        objc2::rc::Retained::into_super(chip)
    }
}
