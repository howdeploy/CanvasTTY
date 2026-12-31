//! WebView2 can commit a failed URL and discard the forward list.
//! Remember successful address-bar navigations per tab, in memory only.
//! Never replay a form submission or an engine-initiated navigation.
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct History {
    pages: VecDeque<String>,
    current: usize,
    moving: Option<usize>,
    recovering: bool,
}

impl History {
    pub fn failed(&mut self) {
        self.moving = None;
        self.recovering = !self.pages.is_empty();
    }

    pub fn cancel(&mut self) {
        self.moving = None;
    }

    pub fn commit(&mut self, url: &str, requested: Option<&str>) {
        if let Some(target) = self.moving.take()
            && self.pages.get(target).is_some_and(|s| s == url)
        {
            self.current = target;
            return;
        }
        if self.pages.get(self.current).is_some_and(|s| s == url) {
            return;
        }
        // Links, redirects and POST belong to the native history.
        if requested != Some(url) {
            *self = Self::default();
            return;
        }
        self.pages.truncate(self.current + 1);
        self.pages.push_back(url.into());
        if self.pages.len() > 64 {
            self.pages.pop_front();
        }
        self.current = self.pages.len() - 1;
    }

    fn destination(&self, back: bool) -> Option<usize> {
        if back {
            self.current.checked_sub(1)
        } else {
            (self.current + 1 < self.pages.len()).then_some(self.current + 1)
        }
    }

    pub fn available(&self, back: bool) -> Option<bool> {
        self.recovering.then(|| self.destination(back).is_some())
    }

    pub fn begin(&mut self, back: bool) -> Option<String> {
        self.moving = self.destination(back);
        self.moving.map(|index| self.pages[index].clone())
    }
}

#[test]
fn failed_address_never_consumes_the_forward_entry() {
    let mut h = History::default();
    let a = "https://first.test/";
    let b = "https://second.test/";
    h.commit(a, Some(a));
    h.failed();
    h.commit(b, Some(b));
    h.begin(true);
    h.cancel();
    assert_eq!(h.available(false), Some(false));
    assert_eq!(h.begin(true).as_deref(), Some(a));
    h.commit(a, Some(a));
    h.failed();
    assert_eq!(h.available(false), Some(true));
    assert_eq!(h.begin(false).as_deref(), Some(b));
    h.failed();
    assert_eq!(h.begin(false).as_deref(), Some(b));
    h.commit(b, Some(b));
    assert_eq!(h.available(false), Some(false));
    h.commit("https://form.test/", None);
    assert_eq!(h.available(true), None);
    assert_eq!(h.begin(true), None);
}
