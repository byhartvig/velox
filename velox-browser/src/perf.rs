use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();

thread_local! {
    static STRIP_UPDATES: Cell<usize> = const { Cell::new(0) };
}

pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var("VELOX_TRACE").as_deref() == Ok("1"))
}

pub fn event(name: &str, detail: std::fmt::Arguments<'_>) {
    if enabled() {
        let elapsed = START.get_or_init(Instant::now).elapsed();
        eprintln!(
            "velox_perf {name} {:.3} {detail}",
            elapsed.as_secs_f64() * 1000.0
        );
    }
}

pub fn strip_updates() -> usize {
    STRIP_UPDATES.get()
}

pub fn strip_update() {
    if enabled() {
        STRIP_UPDATES.set(STRIP_UPDATES.get() + 1);
    }
}

pub struct Span(&'static str, Option<Instant>);

impl Span {
    pub fn new(name: &'static str) -> Self {
        Self(name, enabled().then(Instant::now))
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            event(
                self.0,
                format_args!("ms={:.3}", start.elapsed().as_secs_f64() * 1000.0),
            );
        }
    }
}

pub const INTERACTION_SETTLE: std::time::Duration = std::time::Duration::from_millis(350);

pub struct DeferredWork {
    pub last_input: Instant,
    pub scheduled: bool,
    pub snapshot_in_flight: Rc<Cell<bool>>,
    pub thumbnails: std::collections::VecDeque<(String, u64)>,
    pub index: std::collections::VecDeque<(String, u64)>,
    pub writes: std::collections::VecDeque<(String, u64, String, String, String)>,
}

impl Default for DeferredWork {
    fn default() -> Self {
        Self {
            last_input: Instant::now(),
            scheduled: false,
            snapshot_in_flight: Default::default(),
            thumbnails: Default::default(),
            index: Default::default(),
            writes: Default::default(),
        }
    }
}

pub fn enqueue(queue: &mut std::collections::VecDeque<(String, u64)>, id: &str, generation: u64) {
    if !queue
        .iter()
        .any(|(queued_id, queued)| queued_id == id && *queued == generation)
    {
        queue.retain(|(queued_id, _)| queued_id != id);
        queue.push_back((id.to_string(), generation));
    }
}

pub fn after(delay: std::time::Duration, callback: impl FnOnce() + Send + 'static) {
    if let Ok(time) = dispatch2::DispatchTime::try_from(delay) {
        let _ = dispatch2::DispatchQueue::main().after(time, callback);
    }
}
