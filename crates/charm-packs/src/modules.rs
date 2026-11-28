//! Clean `Trigger` / `Module` boundary for zero-overhead optional v1.1+ add-on modules.

/// Events emitted by the core runtime that optional add-on modules can react to.
#[derive(Debug, Clone)]
pub enum TriggerEvent {
    GrabStart,
    GrabRelease { speed: f32 },
    BreezeImpulse { intensity: f32 },
    CharmCollision { impact_speed: f32 },
    IdleSleepEntered,
    IdleSleepWoken,
    Tick { dt: f32 },
}

/// Side-effect commands returned by an enabled `CharmModule`.
#[derive(Debug, Clone)]
pub enum ModuleCommand {
    ApplyImpulse { x: f32, y: f32 },
    PlaySfx { intensity: f32 },
    RequestRedraw,
}

/// Extension trait for optional v1.1+ add-on modules (audio-beat bounce, APNG/GIF, etc.).
///
/// When no modules are registered or enabled, `ModuleRegistry` incurs zero allocations and
/// zero background overhead.
pub trait CharmModule: Send {
    /// Unique identifier for this module (e.g. `"audio-beat"`).
    fn id(&self) -> &str;

    /// Human-readable display name.
    fn display_name(&self) -> &str;

    /// Handles a runtime trigger for `charm_id`, optionally pushing `ModuleCommand`s to `out`.
    fn on_trigger(&mut self, charm_id: u64, event: &TriggerEvent, out: &mut Vec<ModuleCommand>);
}

struct RegisteredModule {
    enabled: bool,
    module: Box<dyn CharmModule>,
}

/// Registry holding optional add-on modules with zero overhead when empty.
#[derive(Default)]
pub struct ModuleRegistry {
    modules: Vec<RegisteredModule>,
}

impl ModuleRegistry {
    /// Creates an empty module registry (0 MB add-on overhead).
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an optional module (disabled by default until explicitly enabled).
    pub fn register(&mut self, module: Box<dyn CharmModule>, enabled: bool) {
        self.modules.push(RegisteredModule { enabled, module });
    }

    /// Enables or disables a registered module by ID.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if let Some(entry) = self.modules.iter_mut().find(|m| m.module.id() == id) {
            entry.enabled = enabled;
            true
        } else {
            false
        }
    }

    /// Returns `true` if at least one module is currently enabled.
    pub fn has_enabled(&self) -> bool {
        self.modules.iter().any(|m| m.enabled)
    }

    /// Dispatches a `TriggerEvent` to all enabled modules, collecting emitted commands.
    pub fn dispatch(&mut self, charm_id: u64, event: &TriggerEvent, out: &mut Vec<ModuleCommand>) {
        if self.modules.is_empty() {
            return;
        }
        for entry in &mut self.modules {
            if entry.enabled {
                entry.module.on_trigger(charm_id, event, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBounceModule;

    impl CharmModule for TestBounceModule {
        fn id(&self) -> &str {
            "test-bounce"
        }

        fn display_name(&self) -> &str {
            "Test Bounce"
        }

        fn on_trigger(
            &mut self,
            _charm_id: u64,
            event: &TriggerEvent,
            out: &mut Vec<ModuleCommand>,
        ) {
            if matches!(event, TriggerEvent::GrabRelease { .. }) {
                out.push(ModuleCommand::ApplyImpulse { x: 10.0, y: -25.0 });
            }
        }
    }

    #[test]
    fn empty_registry_has_zero_active_modules_and_no_commands() {
        let mut reg = ModuleRegistry::new();
        assert!(!reg.has_enabled());
        let mut cmds = Vec::new();
        reg.dispatch(1, &TriggerEvent::GrabStart, &mut cmds);
        assert!(cmds.is_empty());
    }

    #[test]
    fn enabled_module_emits_commands_and_disabled_is_silent() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(TestBounceModule), false);
        let mut cmds = Vec::new();
        reg.dispatch(1, &TriggerEvent::GrabRelease { speed: 400.0 }, &mut cmds);
        assert!(cmds.is_empty());

        assert!(reg.set_enabled("test-bounce", true));
        reg.dispatch(1, &TriggerEvent::GrabRelease { speed: 400.0 }, &mut cmds);
        assert_eq!(cmds.len(), 1);
    }
}
