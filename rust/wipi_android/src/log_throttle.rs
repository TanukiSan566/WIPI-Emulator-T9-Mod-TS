//! 重复警告限流：个别游戏每帧都调用未实现的接口，同一条 `stub` 警告能占日志的九成以上。
//! 每处 WARN 调用点保留前 20 次，之后每 1000 次记一次；ERROR 和 INFO 不受影响。

use std::{collections::HashMap, sync::Mutex};

use tracing::{Level, Metadata, callsite::Identifier};

const KEEP_FIRST: u64 = 20;
const EVERY: u64 = 1000;

fn keep(count: u64) -> bool {
    count <= KEEP_FIRST || count % EVERY == 0
}

#[derive(Default)]
pub struct Throttle(Mutex<HashMap<Identifier, u64>>);

impl Throttle {
    pub fn allow(&self, meta: &Metadata<'_>) -> bool {
        if !meta.is_event() || *meta.level() != Level::WARN {
            return true;
        }
        let Ok(mut counts) = self.0.lock() else { return true };
        let count = counts.entry(meta.callsite()).or_insert(0);
        *count += 1;
        keep(*count)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use tracing_subscriber::{Layer, layer::SubscriberExt};

    use super::{Throttle, keep};

    struct Count(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> Layer<S> for Count {
        fn on_event(&self, _: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn throttles_warnings_only() {
        let seen = Arc::new(AtomicUsize::new(0));
        let throttle = Throttle::default();
        let layer = Count(seen.clone()).with_filter(tracing_subscriber::filter::dynamic_filter_fn(move |meta, _| throttle.allow(meta)));
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            for _ in 0..100 {
                tracing::warn!("stub");
                tracing::error!("real");
            }
        });
        assert_eq!(seen.load(Ordering::Relaxed), 20 + 100);
    }

    #[test]
    fn keeps_first_then_samples() {
        assert_eq!((1..=3000).filter(|&n| keep(n)).count(), 23);
    }
}
