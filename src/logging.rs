use tracing_subscriber::{Layer, filter::Targets, layer::SubscriberExt, util::SubscriberInitExt};

#[cfg(target_os = "macos")]
use tracing::{Event, Level, Metadata, field::Field};
#[cfg(target_os = "macos")]
use tracing_log::NormalizeEvent;
#[cfg(target_os = "macos")]
use tracing_subscriber::{
    filter::FilterExt,
    layer::{Context, Filter},
};

pub fn init() {
    let default = if cfg!(debug_assertions) {
        "warn,netease_music_gpui=debug"
    } else {
        "warn,netease_music_gpui=info"
    };
    let filter = std::env::var("RUST_LOG").unwrap_or_else(|_| default.into());
    let filter = filter.parse::<Targets>().unwrap_or_else(|_| {
        eprintln!("无效的 RUST_LOG，使用默认日志级别");
        default.parse().unwrap()
    });
    #[cfg(target_os = "macos")]
    let filter = filter.and(SkipDuplicateSystemFonts);
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(std::io::stderr)
                .with_filter(filter),
        )
        .try_init();
}

#[cfg(target_os = "macos")]
struct SkipDuplicateSystemFonts;

#[cfg(target_os = "macos")]
impl<S> Filter<S> for SkipDuplicateSystemFonts {
    fn enabled(&self, _: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        true
    }

    fn event_enabled(&self, event: &Event<'_>, _: &Context<'_, S>) -> bool {
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        if *metadata.level() != Level::WARN || metadata.target() != "gpui_apple::text_system" {
            return true;
        }

        // Core Text can list multiple faces under the same PostScript name.
        // GPUI already keeps one face per name for this system family.
        let mut duplicate = false;
        event.record(&mut |field: &Field, value: &dyn std::fmt::Debug| {
            if field.name() == "message" {
                let message = format!("{value:?}");
                duplicate = message.starts_with("skipping duplicate font ")
                    && message.ends_with(r#" in family ".AppleSystemUIFont""#);
            }
        });
        !duplicate
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct CountEvents(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> Layer<S> for CountEvents {
        fn on_event(&self, _: &Event<'_>, _: Context<'_, S>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn filters_only_duplicate_core_text_system_fonts() {
        const TARGET: &str = "gpui_apple::text_system";
        const DUPLICATE: &str = "skipping duplicate font \"System Font Bold\" with PostScript name \".SFNS-Bold\" in family \".AppleSystemUIFont\"";
        let count = Arc::new(AtomicUsize::new(0));
        let levels = "warn".parse::<Targets>().unwrap();
        let subscriber = tracing_subscriber::registry()
            .with(CountEvents(count.clone()).with_filter(levels.and(SkipDuplicateSystemFonts)));

        tracing::subscriber::with_default(subscriber, || {
            let cases = [
                (TARGET, DUPLICATE, 0),
                (TARGET, "system font has no PostScript name; skipping", 1),
                (TARGET, "skipping duplicate font in family \"Other\"", 2),
                ("another_module", DUPLICATE, 3),
            ];
            for (target, message, expected) in cases {
                tracing_log::format_trace(
                    &log::Record::builder()
                        .target(target)
                        .level(log::Level::Warn)
                        .args(format_args!("{message}"))
                        .build(),
                )
                .unwrap();
                assert_eq!(count.load(Ordering::Relaxed), expected);
            }
        });
    }
}
