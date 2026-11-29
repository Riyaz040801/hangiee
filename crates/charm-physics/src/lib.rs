//! Fixed-timestep Verlet chain and rigid charm tilt physics for Hangiee.

use glam::Vec2;
use serde::{Deserialize, Serialize};

/// How the charm's top anchor point is constrained on its monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AnchorMode {
    /// Slides horizontally along the top edge (`y` stays pinned to `min_y`).
    #[default]
    TopEdge,
    /// Freely pinned anywhere inside the monitor bounds (`x` and `y` both draggable).
    PinAnywhere,
}

impl AnchorMode {
    /// Human-readable label for UI controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::TopEdge => "Top Edge",
            Self::PinAnywhere => "Pin Anywhere",
        }
    }
}

/// Configuration parameters for a hanging charm chain simulation.
#[derive(Debug, Clone)]
pub struct PhysicsConfig {
    /// World-space anchor position in logical pixels.
    pub anchor: Vec2,
    /// Constraint mode (`TopEdge` vs `PinAnywhere`).
    pub anchor_mode: AnchorMode,
    /// Optional inclusive horizontal bounds `(min_x, max_x)` for dragging the top anchor.
    pub anchor_x_bounds: Option<(f32, f32)>,
    /// Optional inclusive vertical bounds `(min_y, max_y)` for dragging in `PinAnywhere` mode.
    pub anchor_y_bounds: Option<(f32, f32)>,
    /// Number of chain segments (there are `link_count + 1` nodes).
    pub link_count: usize,
    /// Rest length of each chain segment in logical pixels.
    pub link_length: f32,
    /// Downward gravitational acceleration in logical px/s².
    pub gravity: f32,
    /// Per-step velocity retention factor in `(0.0, 1.0]` (e.g. `0.988`).
    pub damping: f32,
    /// Multiplier for cursor breeze impulse (`0.0` disables cursor breeze).
    pub breeze_sensitivity: f32,
    /// Maximum rigid charm swing angle in degrees.
    pub max_swing_deg: f32,
    /// Effective mass of the charm body (scales breeze/drag responsiveness).
    pub charm_mass: f32,
    /// Offset from the charm center to its keyring/hook point in local charm coordinates.
    pub charm_hook_offset: Vec2,
    /// Number of Verlet distance constraint relaxation iterations per fixed step.
    pub constraint_iterations: usize,
    /// Fixed simulation timestep in seconds.
    pub fixed_dt: f32,
    /// Linear speed threshold (logical px/s) below which nodes count as still.
    pub settle_linear_speed: f32,
    /// Angular speed threshold (rad/s) below which charm rotation counts as still.
    pub settle_angular_speed: f32,
    /// Duration (seconds) of continuous stillness before entering Idle Sleep.
    pub settle_delay_secs: f32,
}

impl Default for PhysicsConfig {
    fn default() -> Self {
        Self {
            anchor: Vec2::new(400.0, 0.0),
            anchor_mode: AnchorMode::TopEdge,
            anchor_x_bounds: None,
            anchor_y_bounds: None,
            link_count: 8,
            link_length: 14.0,
            gravity: 1900.0,
            damping: 0.992,
            breeze_sensitivity: 0.75,
            max_swing_deg: 65.0,
            charm_mass: 1.1,
            charm_hook_offset: Vec2::new(0.0, -34.0),
            constraint_iterations: 18,
            fixed_dt: 1.0 / 120.0,
            settle_linear_speed: 2.5,
            settle_angular_speed: 0.025,
            settle_delay_secs: 0.45,
        }
    }
}

/// Which part of the hanging assembly is currently grabbed by the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrabTarget {
    /// Dragging the charm body / bottom of the chain (releases with fling velocity).
    Charm,
    /// Sliding the top clasp along the top screen edge or anywhere in `PinAnywhere` mode.
    Anchor,
}

#[derive(Debug, Clone)]
struct GrabState {
    target: GrabTarget,
    pointer: Vec2,
    grab_offset: Vec2,
    smoothed_vel: Vec2,
}

/// Simulates a hanging chain of Verlet nodes and an attached rotating charm.
#[derive(Debug, Clone)]
pub struct CharmPhysics {
    config: PhysicsConfig,
    nodes: Vec<Vec2>,
    prev_nodes: Vec<Vec2>,
    interp_prev_nodes: Vec<Vec2>,
    render_nodes: Vec<Vec2>,
    angle: f32,
    prev_angle: f32,
    render_angle: f32,
    angular_vel: f32,
    grab: Option<GrabState>,
    accumulator: f32,
    settle_timer: f32,
    settled: bool,
}

impl CharmPhysics {
    /// Creates a new simulation initialized at rest hanging vertically below `config.anchor`.
    pub fn new(mut config: PhysicsConfig) -> Self {
        config.link_count = config.link_count.clamp(1, 48);
        config.link_length = config.link_length.clamp(2.0, 64.0);
        config.charm_mass = config.charm_mass.max(0.1);
        config.fixed_dt = config.fixed_dt.clamp(1.0 / 240.0, 1.0 / 30.0);
        config.constraint_iterations = config.constraint_iterations.clamp(1, 32);
        config.anchor = clamp_anchor_pos(
            config.anchor,
            config.anchor_mode,
            config.anchor_x_bounds,
            config.anchor_y_bounds,
        );

        let node_count = config.link_count + 1;
        let mut nodes = Vec::with_capacity(node_count);
        for i in 0..node_count {
            nodes.push(config.anchor + Vec2::new(0.0, i as f32 * config.link_length));
        }

        Self {
            config,
            prev_nodes: nodes.clone(),
            interp_prev_nodes: nodes.clone(),
            render_nodes: nodes.clone(),
            nodes,
            angle: 0.0,
            prev_angle: 0.0,
            render_angle: 0.0,
            angular_vel: 0.0,
            grab: None,
            accumulator: 0.0,
            settle_timer: 0.0,
            settled: false,
        }
    }

    /// Returns the immutable simulation configuration.
    pub fn config(&self) -> &PhysicsConfig {
        &self.config
    }

    /// Returns the interpolated chain node positions in logical pixels (`[0]` is top anchor, `[last]` is hook).
    #[allow(clippy::misnamed_getters)]
    pub fn nodes(&self) -> &[Vec2] {
        &self.render_nodes
    }

    /// Returns the world position of the top anchor clasp.
    pub fn anchor(&self) -> Vec2 {
        self.render_nodes[0]
    }

    /// Returns the active anchor mode.
    pub fn anchor_mode(&self) -> AnchorMode {
        self.config.anchor_mode
    }

    /// Returns the world position of the bottom keyring/hook node.
    pub fn hook_pos(&self) -> Vec2 {
        *self
            .render_nodes
            .last()
            .expect("chain always has at least 2 nodes")
    }

    /// Returns the interpolated charm tilt angle in radians (`0.0` = hanging straight down).
    #[allow(clippy::misnamed_getters)]
    pub fn angle(&self) -> f32 {
        self.render_angle
    }

    /// Returns the current instantaneous velocity of the hook node in logical px/s.
    pub fn hook_velocity(&self) -> Vec2 {
        let last = self.nodes.len() - 1;
        (self.nodes[last] - self.prev_nodes[last]) / self.config.fixed_dt
    }

    /// Returns the current instantaneous speed of the hook node in logical px/s.
    pub fn hook_speed(&self) -> f32 {
        self.hook_velocity().length()
    }

    /// Returns the world-space center of the charm body in logical pixels.
    pub fn charm_center(&self) -> Vec2 {
        let rotated_hook = rotate_vec2(self.config.charm_hook_offset, self.render_angle);
        self.hook_pos() - rotated_hook
    }

    /// Returns `true` when the simulation has reached Idle Sleep (0 FPS rendering).
    pub fn is_settled(&self) -> bool {
        self.settled && self.grab.is_none()
    }

    /// Returns `true` if the user is currently grabbing the charm or anchor.
    pub fn is_grabbed(&self) -> bool {
        self.grab.is_some()
    }

    /// Returns which part of the assembly is currently grabbed, if any.
    pub fn grab_target(&self) -> Option<GrabTarget> {
        self.grab.as_ref().map(|g| g.target)
    }

    /// Wakes the simulation from Idle Sleep so rendering and integration resume.
    pub fn wake(&mut self) {
        self.settled = false;
        self.settle_timer = 0.0;
    }

    /// Resets the chain to hang cleanly at rest from its current anchor and wakes it.
    pub fn reset(&mut self) {
        let anchor = self.config.anchor;
        for (i, node) in self.nodes.iter_mut().enumerate() {
            *node = anchor + Vec2::new(0.0, i as f32 * self.config.link_length);
        }
        self.prev_nodes.clone_from(&self.nodes);
        self.interp_prev_nodes.clone_from(&self.nodes);
        self.render_nodes.clone_from(&self.nodes);
        self.angle = 0.0;
        self.prev_angle = 0.0;
        self.render_angle = 0.0;
        self.angular_vel = 0.0;
        self.grab = None;
        self.accumulator = 0.0;
        self.wake();
    }

    /// Configures horizontal drag bounds `(min_x, max_x)` for the top anchor and clamps it.
    pub fn set_anchor_x_bounds(&mut self, min_x: f32, max_x: f32) {
        let lo = min_x.min(max_x);
        let hi = min_x.max(max_x);
        self.config.anchor_x_bounds = Some((lo, hi));
        let clamped = clamp_anchor_pos(
            self.config.anchor,
            self.config.anchor_mode,
            self.config.anchor_x_bounds,
            self.config.anchor_y_bounds,
        );
        self.set_anchor(clamped);
    }

    /// Configures both horizontal and vertical drag bounds `(min, max)` for the anchor.
    pub fn set_anchor_bounds(&mut self, min: Vec2, max: Vec2) {
        self.config.anchor_x_bounds = Some((min.x.min(max.x), min.x.max(max.x)));
        self.config.anchor_y_bounds = Some((min.y.min(max.y), min.y.max(max.y)));
        let clamped = clamp_anchor_pos(
            self.config.anchor,
            self.config.anchor_mode,
            self.config.anchor_x_bounds,
            self.config.anchor_y_bounds,
        );
        self.set_anchor(clamped);
    }

    /// Switches between `AnchorMode::TopEdge` and `AnchorMode::PinAnywhere`.
    pub fn set_anchor_mode(&mut self, mode: AnchorMode) {
        if self.config.anchor_mode == mode {
            return;
        }
        let prev_anchor = self.config.anchor;
        self.config.anchor_mode = mode;
        let clamped = clamp_anchor_pos(
            prev_anchor,
            mode,
            self.config.anchor_x_bounds,
            self.config.anchor_y_bounds,
        );
        if (clamped - prev_anchor).length() > 16.0 {
            // Large snap (e.g., PinAnywhere -> TopEdge): translate all nodes uniformly
            // so the chain does not whip violently.
            let delta = clamped - prev_anchor;
            self.config.anchor = clamped;
            for (node, prev) in self.nodes.iter_mut().zip(self.prev_nodes.iter_mut()) {
                *node += delta;
                *prev += delta;
            }
            self.render_nodes.clone_from(&self.nodes);
            self.interp_prev_nodes.clone_from(&self.nodes);
            self.wake();
        } else {
            self.set_anchor(clamped);
        }
    }

    /// Updates the local offset from charm center to its keyring/hook point and wakes physics.
    pub fn set_charm_hook_offset(&mut self, hook_offset: Vec2) {
        if (self.config.charm_hook_offset - hook_offset).length_squared() < 1e-4 {
            return;
        }
        self.config.charm_hook_offset = hook_offset;
        self.wake();
    }

    /// Updates the number of chain segments dynamically while preserving existing chain motion.
    pub fn set_link_count(&mut self, link_count: usize) {
        let link_count = link_count.clamp(1, 48);
        if link_count == self.config.link_count {
            return;
        }
        let target_nodes = link_count + 1;
        if target_nodes > self.nodes.len() {
            while self.nodes.len() < target_nodes {
                let tail = *self.nodes.last().expect("chain always has nodes");
                let prev_tail = *self.prev_nodes.last().expect("chain always has prev_nodes");
                let offset = Vec2::new(0.0, self.config.link_length);
                self.nodes.push(tail + offset);
                self.prev_nodes.push(prev_tail + offset);
            }
        } else {
            self.nodes.truncate(target_nodes);
            self.prev_nodes.truncate(target_nodes);
        }
        self.render_nodes.clone_from(&self.nodes);
        self.interp_prev_nodes.clone_from(&self.nodes);
        self.config.link_count = link_count;
        self.wake();
    }

    /// Updates the rest length of each chain segment and wakes physics.
    pub fn set_link_length(&mut self, link_length: f32) {
        let link_length = link_length.clamp(2.0, 64.0);
        if (self.config.link_length - link_length).abs() < 1e-3 {
            return;
        }
        self.config.link_length = link_length;
        self.wake();
    }

    /// Updates charm mass, damping, breeze sensitivity, and max swing angle from a `.charm` pack.
    pub fn set_tuning(
        &mut self,
        charm_mass: f32,
        damping: f32,
        breeze_sensitivity: f32,
        max_swing_deg: f32,
    ) {
        if charm_mass.is_finite() {
            self.config.charm_mass = charm_mass.clamp(0.1, 10.0);
        }
        if damping.is_finite() {
            self.config.damping = damping.clamp(0.85, 0.999);
        }
        if breeze_sensitivity.is_finite() {
            self.config.breeze_sensitivity = breeze_sensitivity.clamp(0.0, 2.0);
        }
        if max_swing_deg.is_finite() {
            self.config.max_swing_deg = max_swing_deg.clamp(5.0, 89.0);
        }
        self.wake();
    }

    /// Moves the top anchor point and wakes the simulation without injecting a velocity spike.
    pub fn set_anchor(&mut self, anchor: Vec2) {
        let clamped = clamp_anchor_pos(
            anchor,
            self.config.anchor_mode,
            self.config.anchor_x_bounds,
            self.config.anchor_y_bounds,
        );
        if (self.config.anchor - clamped).length_squared() < 1e-4 {
            return;
        }
        let delta = clamped - self.config.anchor;
        self.config.anchor = clamped;
        self.nodes[0] = clamped;
        self.prev_nodes[0] = clamped;
        // Translate both current and previous positions equally to avoid artificial impulse spikes.
        for (node, prev) in self
            .nodes
            .iter_mut()
            .zip(self.prev_nodes.iter_mut())
            .skip(1)
        {
            *node += delta * 0.25;
            *prev += delta * 0.25;
        }
        self.render_nodes.clone_from(&self.nodes);
        self.interp_prev_nodes.clone_from(&self.nodes);
        self.wake();
    }

    /// Starts a pointer grab on either the charm/chain or top anchor clasp.
    pub fn begin_grab(&mut self, pointer: Vec2, target: GrabTarget) {
        let grab_offset = match target {
            GrabTarget::Charm => self.hook_pos() - pointer,
            GrabTarget::Anchor => self.config.anchor - pointer,
        };
        self.grab = Some(GrabState {
            target,
            pointer,
            grab_offset,
            smoothed_vel: Vec2::ZERO,
        });
        self.wake();
    }

    /// Updates an active pointer grab and tracks sample-rate-independent smoothed drag velocity.
    pub fn move_grab(&mut self, pointer: Vec2, dt: f32) {
        let Some(grab) = &mut self.grab else {
            return;
        };
        let dt = dt.clamp(1.0 / 1000.0, 0.1);
        let inst_vel = ((pointer - grab.pointer) / dt).clamp_length_max(2800.0);
        let alpha = 1.0 - (-dt / 0.025).exp();
        grab.smoothed_vel = grab.smoothed_vel.lerp(inst_vel, alpha);
        grab.pointer = pointer;
        self.wake();
    }

    /// Releases the active grab and imparts fling momentum if the charm was grabbed.
    pub fn end_grab(&mut self) {
        let Some(grab) = self.grab.take() else {
            return;
        };
        if grab.target == GrabTarget::Charm {
            let fling_vel = grab.smoothed_vel.clamp_length_max(2200.0);
            let step_disp = fling_vel * self.config.fixed_dt;
            let len = self.nodes.len();
            for i in 1..len {
                let weight = (i as f32 / (len - 1) as f32).powf(1.5);
                self.prev_nodes[i] = self.nodes[i] - step_disp * weight;
            }
            self.angular_vel = (self.angular_vel - fling_vel.x * 0.008).clamp(-12.0, 12.0);
        }
        self.wake();
    }

    /// Applies an external impulse (e.g. charm-to-charm collision bounce) to the lower chain.
    pub fn apply_impulse(&mut self, vel: Vec2) {
        if self.grab.is_some() {
            return;
        }
        let clamped = vel.clamp_length_max(900.0);
        let step_disp = clamped * self.config.fixed_dt;
        let len = self.nodes.len();
        for (i, prev) in self.prev_nodes.iter_mut().enumerate().skip(1) {
            let weight = i as f32 / (len - 1) as f32;
            *prev -= step_disp * weight;
        }
        self.angular_vel = (self.angular_vel - clamped.x * 0.004).clamp(-8.0, 8.0);
        self.wake();
    }

    /// Applies an aerodynamic cursor breeze impulse when the pointer passes quickly near the charm.
    pub fn apply_breeze(&mut self, cursor_pos: Vec2, cursor_delta: Vec2, dt: f32) {
        if self.grab.is_some()
            || self.config.breeze_sensitivity <= 0.0
            || cursor_delta.length_squared() <= 0.25
        {
            return;
        }
        let dt = dt.clamp(1.0 / 1000.0, 0.1);
        let speed = cursor_delta.length() / dt;
        if speed < 60.0 {
            return;
        }

        let center = self.charm_center();
        let influence_radius = 150.0;
        let dist = cursor_pos.distance(center);
        if dist > influence_radius {
            return;
        }

        let falloff = 1.0 - (dist / influence_radius);
        let impulse = (cursor_delta / dt).clamp_length_max(1800.0)
            * (self.config.breeze_sensitivity * falloff * 0.022 / self.config.charm_mass);

        let len = self.nodes.len();
        for i in 1..len {
            let weight = i as f32 / (len - 1) as f32;
            self.prev_nodes[i] -= impulse * self.config.fixed_dt * weight;
        }
        self.angular_vel = (self.angular_vel - impulse.x * 0.003).clamp(-8.0, 8.0);
        self.wake();
    }

    /// Advances the simulation by `frame_dt` seconds.
    ///
    /// Returns `true` if the simulation is active (frame should be drawn),
    /// or `false` if in Idle Sleep (0 FPS).
    pub fn step(&mut self, frame_dt: f32) -> bool {
        if self.is_settled() {
            return false;
        }
        if !frame_dt.is_finite() || frame_dt <= 0.0 {
            return true;
        }

        let clamped_dt = frame_dt.clamp(0.0, 0.05);
        self.accumulator += clamped_dt;

        let fixed_dt = self.config.fixed_dt;
        let mut steps = 0usize;
        while self.accumulator >= fixed_dt {
            self.step_fixed(fixed_dt);
            self.accumulator -= fixed_dt;
            steps += 1;
        }

        if steps > 0 {
            self.evaluate_idle_sleep(steps as f32 * fixed_dt);
        }

        if self.is_settled() {
            self.render_nodes.clone_from(&self.nodes);
            self.render_angle = self.angle;
            return false;
        }

        let alpha = (self.accumulator / fixed_dt).clamp(0.0, 1.0);
        for ((out, prev), cur) in self
            .render_nodes
            .iter_mut()
            .zip(self.interp_prev_nodes.iter())
            .zip(self.nodes.iter())
        {
            *out = prev.lerp(*cur, alpha);
        }
        self.render_angle = self.prev_angle + (self.angle - self.prev_angle) * alpha;
        true
    }

    fn step_fixed(&mut self, dt: f32) {
        self.interp_prev_nodes.clone_from(&self.nodes);
        let node_count = self.nodes.len();
        let damping = self.config.damping;
        let gravity_disp = Vec2::new(0.0, self.config.gravity * dt * dt);

        // 1. Apply active anchor drag before Verlet integration, clamped to monitor bounds.
        if let Some(grab) = &self.grab
            && grab.target == GrabTarget::Anchor
        {
            let desired = grab.pointer + grab.grab_offset;
            self.config.anchor = clamp_anchor_pos(
                desired,
                self.config.anchor_mode,
                self.config.anchor_x_bounds,
                self.config.anchor_y_bounds,
            );
        }

        // 2. Verlet integration for free nodes.
        self.nodes[0] = self.config.anchor;
        self.prev_nodes[0] = self.config.anchor;

        for i in 1..node_count {
            let cur = self.nodes[i];
            let vel = (cur - self.prev_nodes[i]) * damping;
            self.prev_nodes[i] = cur;
            self.nodes[i] = cur + vel + gravity_disp;
        }

        // 3. Apply charm grab pin to hook node if dragging the charm.
        if let Some(grab) = &self.grab
            && grab.target == GrabTarget::Charm
        {
            let target_hook = grab.pointer + grab.grab_offset;
            let last = node_count - 1;
            self.nodes[last] = self.nodes[last].lerp(target_hook, 0.65);
        }

        // 4. Solve distance constraints iteratively.
        let rest_len = self.config.link_length;
        for _ in 0..self.config.constraint_iterations {
            self.nodes[0] = self.config.anchor;
            for i in 0..(node_count - 1) {
                let a = self.nodes[i];
                let b = self.nodes[i + 1];
                let delta = b - a;
                let dist = delta.length();
                if dist > 1e-5 {
                    let diff = (dist - rest_len) / dist;
                    if i == 0 {
                        self.nodes[i + 1] -= delta * diff;
                    } else {
                        let half = delta * (0.5 * diff);
                        self.nodes[i] += half;
                        self.nodes[i + 1] -= half;
                    }
                } else {
                    self.nodes[i + 1] = a + Vec2::new(0.0, rest_len);
                }
            }
        }

        // 5. Rigid charm angular tilt coupled to the bottom chain segment tangent.
        let last = node_count - 1;
        let tangent = self.nodes[last] - self.nodes[last - 1];
        let target_angle = -tangent.x.atan2(tangent.y.max(1.0));
        let max_rad = self.config.max_swing_deg.to_radians();
        let target_angle = target_angle.clamp(-max_rad, max_rad);

        let stiffness = 95.0 / self.config.charm_mass;
        let angular_damping = 10.5;
        let torque = (target_angle - self.angle) * stiffness - self.angular_vel * angular_damping;
        self.prev_angle = self.angle;
        self.angular_vel += torque * dt;
        self.angle = (self.angle + self.angular_vel * dt).clamp(-max_rad, max_rad);
    }

    fn evaluate_idle_sleep(&mut self, elapsed_dt: f32) {
        if self.grab.is_some() {
            self.settle_timer = 0.0;
            self.settled = false;
            return;
        }

        let inv_dt = 1.0 / self.config.fixed_dt;
        let mut max_speed = 0.0f32;
        for i in 1..self.nodes.len() {
            let speed = (self.nodes[i] - self.prev_nodes[i]).length() * inv_dt;
            max_speed = max_speed.max(speed);
        }

        let last = self.nodes.len() - 1;
        let near_vertical_rest =
            self.angle.abs() < 0.03 && (self.nodes[last].x - self.nodes[0].x).abs() < 2.5;

        if near_vertical_rest
            && max_speed < self.config.settle_linear_speed
            && self.angular_vel.abs() < self.config.settle_angular_speed
        {
            self.settle_timer += elapsed_dt;
            if self.settle_timer >= self.config.settle_delay_secs {
                self.prev_nodes.clone_from(&self.nodes);
                self.render_nodes.clone_from(&self.nodes);
                self.angular_vel = 0.0;
                self.prev_angle = self.angle;
                self.render_angle = self.angle;
                self.settled = true;
            }
        } else {
            self.settle_timer = 0.0;
            self.settled = false;
        }
    }
}

#[inline]
fn clamp_anchor_pos(
    pos: Vec2,
    mode: AnchorMode,
    x_bounds: Option<(f32, f32)>,
    y_bounds: Option<(f32, f32)>,
) -> Vec2 {
    let safe_x = if pos.x.is_finite() { pos.x } else { 400.0 };
    let safe_y = if pos.y.is_finite() { pos.y } else { 0.0 };
    let x = match x_bounds {
        Some((lo, hi)) => safe_x.clamp(lo.min(hi), lo.max(hi)),
        None => safe_x,
    };
    let y = match mode {
        AnchorMode::TopEdge => y_bounds.map(|(lo, hi)| lo.min(hi)).unwrap_or(0.0),
        AnchorMode::PinAnywhere => match y_bounds {
            Some((lo, hi)) => safe_y.clamp(lo.min(hi), lo.max(hi)),
            None => safe_y.max(0.0),
        },
    };
    Vec2::new(x, y)
}

/// Rotates a 2D vector in screen coordinates (`+x` right, `+y` down) by `angle` radians.
#[inline]
pub fn rotate_vec2(v: Vec2, angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_vertical_chain_and_settles_to_idle_sleep() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        assert!(!physics.is_settled());
        assert_eq!(physics.nodes().len(), 9);
        assert_eq!(physics.anchor(), Vec2::new(400.0, 0.0));

        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        assert!(
            physics.is_settled(),
            "chain at rest should enter Idle Sleep"
        );
        assert!(
            !physics.step(1.0 / 60.0),
            "step() must return false during Idle Sleep"
        );
    }

    #[test]
    fn high_refresh_rate_settles_in_consistent_wall_time() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        for _ in 0..144 {
            physics.step(1.0 / 240.0);
        }
        assert!(physics.is_settled());
    }

    #[test]
    fn nan_and_negative_dt_do_not_poison_simulation() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        assert!(physics.step(f32::NAN));
        assert!(physics.step(-0.5));
        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        assert!(physics.is_settled());
    }

    #[test]
    fn anchor_drag_respects_horizontal_bounds_and_pin_anywhere_vertical_bounds() {
        let mut physics = CharmPhysics::new(PhysicsConfig {
            anchor: Vec2::new(200.0, 0.0),
            anchor_mode: AnchorMode::TopEdge,
            anchor_x_bounds: Some((24.0, 500.0)),
            anchor_y_bounds: Some((0.0, 600.0)),
            ..Default::default()
        });
        physics.begin_grab(Vec2::new(200.0, 0.0), GrabTarget::Anchor);
        physics.move_grab(Vec2::new(900.0, 250.0), 1.0 / 60.0);
        physics.step(1.0 / 60.0);
        assert!((physics.anchor().x - 500.0).abs() < 1e-4);
        assert!(
            physics.anchor().y.abs() < 1e-4,
            "TopEdge mode must stay pinned at top y"
        );
        physics.end_grab();

        physics.set_anchor_mode(AnchorMode::PinAnywhere);
        physics.begin_grab(physics.anchor(), GrabTarget::Anchor);
        physics.move_grab(Vec2::new(300.0, 220.0), 1.0 / 60.0);
        physics.step(1.0 / 60.0);
        assert!((physics.anchor().x - 300.0).abs() < 1e-4);
        assert!((physics.anchor().y - 220.0).abs() < 1e-4);
    }

    #[test]
    fn set_anchor_does_not_inject_velocity_spike() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        physics.set_anchor(Vec2::new(800.0, 0.0));
        physics.step(1.0 / 120.0);
        assert!((physics.hook_pos().x - 800.0).abs() < 350.0);
    }

    #[test]
    fn preserves_chain_segment_lengths_under_swing() {
        let cfg = PhysicsConfig {
            link_count: 6,
            link_length: 16.0,
            ..Default::default()
        };
        let mut physics = CharmPhysics::new(cfg.clone());
        physics.begin_grab(physics.hook_pos(), GrabTarget::Charm);
        physics.move_grab(physics.hook_pos() + Vec2::new(140.0, -40.0), 1.0 / 60.0);
        for _ in 0..10 {
            physics.step(1.0 / 60.0);
        }
        physics.end_grab();

        for _ in 0..30 {
            physics.step(1.0 / 60.0);
            for pair in physics.nodes().windows(2) {
                let dist = pair[0].distance(pair[1]);
                assert!(
                    (dist - cfg.link_length).abs() < 1.5,
                    "segment stretched/compressed too far: {dist}"
                );
            }
        }
    }

    #[test]
    fn grab_and_fling_wakes_and_swings_then_settles() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        assert!(physics.is_settled());

        let start = physics.hook_pos();
        physics.begin_grab(start, GrabTarget::Charm);
        assert!(!physics.is_settled());

        physics.move_grab(start + Vec2::new(80.0, -20.0), 1.0 / 60.0);
        physics.step(1.0 / 60.0);
        physics.end_grab();

        physics.step(1.0 / 60.0);
        assert!((physics.hook_pos().x - physics.anchor().x).abs() > 10.0);

        for _ in 0..600 {
            physics.step(1.0 / 60.0);
        }
        assert!(physics.is_settled());
    }

    #[test]
    fn cursor_breeze_nudges_nearby_charm_and_ignores_distant_cursor() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        assert!(physics.is_settled());

        physics.apply_breeze(Vec2::new(10.0, 10.0), Vec2::new(40.0, 0.0), 1.0 / 60.0);
        assert!(physics.is_settled());

        let center = physics.charm_center();
        physics.apply_breeze(center, Vec2::new(30.0, 0.0), 1.0 / 60.0);
        assert!(!physics.is_settled());
        physics.step(1.0 / 60.0);
        assert!(physics.hook_pos().x > physics.anchor().x);
    }

    #[test]
    fn charm_center_tilts_consistent_with_chain_swing_direction() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        let start = physics.hook_pos();
        physics.begin_grab(start, GrabTarget::Charm);
        physics.move_grab(start + Vec2::new(60.0, 0.0), 1.0 / 60.0);
        for _ in 0..20 {
            physics.step(1.0 / 60.0);
        }
        assert!(physics.angle() < 0.0);
        assert!(physics.charm_center().x >= physics.hook_pos().x);
    }

    #[test]
    fn dynamic_link_count_and_hook_offset_preserve_valid_chain() {
        let mut physics = CharmPhysics::new(PhysicsConfig::default());
        physics.set_link_count(14);
        assert_eq!(physics.nodes().len(), 15);
        physics.step(1.0 / 60.0);

        physics.set_link_count(4);
        assert_eq!(physics.nodes().len(), 5);
        physics.set_charm_hook_offset(Vec2::new(10.0, -20.0));
        assert!(!physics.is_settled());
    }
}
