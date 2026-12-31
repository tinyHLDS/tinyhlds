//! Counts touches per entity class. A touch is counted under the class of the entity
//! that was touched (`touched`), which is the trigger or pickup in a touch pair.

use std::collections::BTreeMap;

use gs_hooks::Status;
use gs_hooks::PRIORITY_DEFAULT;
use gs_mod::{Plugin, PluginInfo, Registrar, Shared};

/// Touches by class name, read through `counts`.
pub struct TouchLog {
    counts: Shared<BTreeMap<String, u64>>,
}

impl TouchLog {
    pub fn new() -> Self {
        TouchLog {
            counts: Shared::new(BTreeMap::new()),
        }
    }

    /// The counts, for the host or a test to read. The map is shared with the handler.
    pub fn counts(&self) -> Shared<BTreeMap<String, u64>> {
        self.counts.clone()
    }
}

impl Default for TouchLog {
    fn default() -> Self {
        Self::new()
    }
}

impl<G: 'static> Plugin<G> for TouchLog {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "example-touchlog",
            version: env!("CARGO_PKG_VERSION"),
            author: "tinyhlds",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String> {
        let counts = self.counts.clone();
        reg.pre_touch(PRIORITY_DEFAULT, move |_g, eng, a| {
            let class = eng
                .ent(a.touched)
                .map(|v| v.classname.clone())
                .unwrap_or_default();
            counts.with(|c| *c.entry(class).or_insert(0) += 1);
            Status::Ignored
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_engine::spawn::GameHooks;
    use gs_hooks::surface::EntVars;
    use gs_mod::testutil::MockEngine;
    use gs_mod::{HostConfig, PluginHost};

    fn ent(classname: &str) -> Option<EntVars> {
        Some(EntVars {
            classname: classname.to_string(),
            ..EntVars::default()
        })
    }

    #[test]
    fn touches_count_under_the_touched_class_and_stop_after_unload() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            ents: vec![
                None,
                None,
                ent("trigger_hurt"),
                None,
                None,
                ent("func_door"),
            ],
            ..MockEngine::default()
        };
        let log = TouchLog::new();
        let counts = log.counts();
        let id = host
            .load(Box::new(log), &mut hooks, &mut eng, None)
            .expect("load");

        for (touched, other) in [(2, 1), (2, 1), (5, 1), (9, 1)] {
            hooks
                .touch
                .dispatch(&mut (), &mut eng, touched, other, |_g, _eng, _t, _o| ());
        }
        assert_eq!(
            counts.with(|c| c.clone()),
            BTreeMap::from([
                (String::new(), 1),
                ("func_door".to_string(), 1),
                ("trigger_hurt".to_string(), 2),
            ])
        );

        assert!(host.unload(id, &mut hooks, None));
        hooks
            .touch
            .dispatch(&mut (), &mut eng, 2, 1, |_g, _eng, _t, _o| ());
        assert_eq!(counts.with(|c| c["trigger_hurt"]), 2);
    }
}
