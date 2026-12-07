//! Differential test of the whole driver tick: drives karts of every
//! character over the real tracks with random inputs, through this crate and
//! through the reference C code (`tests/reference/tick.c`: the real
//! `VehPhysProc_Driving_PhysLinear`, `VehPhysGeneral_PhysAngular`,
//! `VehPhysForce_OnApplyForces`, `COLL_MOVED_PlayerSearch`,
//! `COLL_FIXED_PlayerSearch` and `VehPhysGeneral_JumpAndFriction` run in
//! `MainFrame`'s order), and requires the same driver after every tick.
//!
//! The C side is built with `gcc -m32` from `reference/ctr-native`; the test is
//! skipped (with a note) if the reference or the disc image is unavailable.
//! `VEHICLE_TICK_RUNS` and `VEHICLE_TICK_TICKS` override the number of runs per
//! track and ticks per run.
//!
//! The C side does not run the audio and particle stages; the kart is alone, so its
//! `CollideDrivers` only has the turbo pads and the pushback to do.
//!
//! The exhaust fire is compared too: the C side's turbo thread is `VehTurbo.c`'s, ticked after
//! the drivers' stages and destroyed before the HUD's jump meter, as in `MainFrame`; its state
//! is compared with the driver's, its roar and the boost's sound with the effects. Now and then
//! a turbo item is fired before a tick, as `VehPickupItem_ShootOnCirclePress` does, and a hit
//! (`VehPickState_NewState`: spin, blast, squish, burn) lands after the stages, where the
//! weapons' buckets land theirs, whatever the kart is doing: boosting, in the air, sliding,
//! spinning or tumbling already. A blast's tumble is `VehStuckProc.c`'s.

#[path = "../../loader/tests/common/mod.rs"]
mod common;
#[path = "../../coll/tests/support/mod.rs"]
#[allow(dead_code)]
mod support;

use std::fmt::Write as _;
use std::path::Path;

use coll::Collision;
use loader::bigindex::{BigIndex, LevFile, Lod};
use loader::dram::DramFile;
use loader::lev::{Level, SVec3};
use loader::level::LevelId;
use support::{Rng, build_driver, describe_level, run_reference};
use vehicle::collide::Feedback;
use vehicle::fire::{self, turbo_type};
use vehicle::pick::damage;
use vehicle::scrub::SCRUBS;
use vehicle::sim::{Racer, after_logic, spawn, start_tick, tick_all};
use vehicle::stats::{CHARACTER_ENGINES, META_PHYS};
use vehicle::terrain::TERRAINS;
use vehicle::{Driver, Effect, Env, Input, MatrixArray, PhysState, audio_slot, buttons};

fn quad(q: Option<u32>) -> i64 {
    q.map_or(-1, i64::from)
}

/// The driver's fields in the order of the C driver's `fields` table, with the
/// C expressions that name them.
fn fields(d: &Driver) -> Vec<(&'static str, i64)> {
    let mut f: Vec<(&'static str, i64)> = Vec::new();
    macro_rules! push {
        ($name:expr, $value:expr) => {
            f.push(($name, $value as i64))
        };
    }
    macro_rules! v3 {
        ($name:literal, $v:expr) => {
            push!(concat!($name, ".x"), $v.x);
            push!(concat!($name, ".y"), $v.y);
            push!(concat!($name, ".z"), $v.z);
        };
    }
    macro_rules! matrix {
        ($name:literal, $m:expr) => {
            push!(concat!($name, ".m[0][0]"), $m.m[0][0]);
            push!(concat!($name, ".m[0][1]"), $m.m[0][1]);
            push!(concat!($name, ".m[0][2]"), $m.m[0][2]);
            push!(concat!($name, ".m[1][0]"), $m.m[1][0]);
            push!(concat!($name, ".m[1][1]"), $m.m[1][1]);
            push!(concat!($name, ".m[1][2]"), $m.m[1][2]);
            push!(concat!($name, ".m[2][0]"), $m.m[2][0]);
            push!(concat!($name, ".m[2][1]"), $m.m[2][1]);
            push!(concat!($name, ".m[2][2]"), $m.m[2][2]);
        };
    }

    push!("d.driverID", d.driver_id);
    push!("d.kartState", d.kart_state);
    push!("d.simpTurnState", d.simp_turn_state);
    push!(
        "phys_state",
        match d.phys_state {
            PhysState::Driving => 0,
            PhysState::SlamWall => 1,
            PhysState::FreezeVShift => 2,
            PhysState::PowerSlide => 3,
            PhysState::SpinFirst => 4,
            PhysState::SpinLast => 5,
            PhysState::SpinStop => 6,
            PhysState::Tumble => 7,
            // The C driver stubs the mask grab out (`Env::respawns` is off).
            PhysState::MaskGrab | PhysState::RevEngine =>
                unreachable!("the oracle's drivers do not respawn"),
            PhysState::PlantEaten => unreachable!("the oracle's drivers are not eaten"),
        }
    );
    // The init to run: the state's own (1), a hit's spin-out (3) or a blast's tumble (4).
    push!(
        "init",
        if d.pending_tumble {
            4
        } else if d.pending_spin {
            3
        } else {
            d.init_pending as i64
        }
    );
    v3!("d.posCurr", d.pos_curr);
    v3!("d.posPrev", d.pos_prev);
    v3!("d.velocity", d.velocity);
    v3!("d.originToCenter", d.origin_to_center);
    push!("d.collisionFlags", d.collision_flags as i16);
    push!("d.stepFlagSet", d.step_flag_set as i32);
    push!("d.actionsFlagSet", d.actions_flag_set as i32);
    push!(
        "d.actionsFlagSetPrevFrame",
        d.actions_flag_set_prev_frame as i32
    );
    push!("d.currBlockTouching", quad(d.curr_block_touching));
    push!("d.underDriver", quad(d.under_driver));
    push!("d.lastValid", quad(d.last_valid));
    v3!("d.normalVecUP", d.normal_vec_up);
    v3!("d.AxisAngle1_normalVec", d.axis_angle1_normal_vec);
    v3!("d.AxisAngle2_normalVec", d.axis_angle2_normal_vec);
    v3!("d.AxisAngle3_normalVec", d.axis_angle3_normal_vec);
    v3!("d.AxisAngle4_normalVec", d.axis_angle4_normal_vec);
    v3!("d.spsHitPos", d.sps_hit_pos);
    v3!("d.spsNormalVec", d.sps_normal_vec);
    v3!("d.posWallColl", d.pos_wall_coll);
    push!("d.vShiftCount", d.v_shift_count);
    push!("d.speed", d.speed);
    push!("d.speedApprox", d.speed_approx);
    push!("d.baseSpeed", d.base_speed);
    push!("d.fireSpeed", d.fire_speed);
    push!("d.fireSpeedCap", d.fire_speed_cap);
    push!("d.jumpHeightCurr", d.jump_height_curr);
    push!("d.jumpHeightPrev", d.jump_height_prev);
    push!("d.xSpeed", d.x_speed);
    push!("d.ySpeed", d.y_speed);
    push!("d.zSpeed", d.z_speed);
    push!("d.speedometerNeedleValue", d.speedometer_needle_value);
    push!("d.reserves", d.reserves);
    push!("d.turbo_outsideTimer", d.turbo_outside_timer);
    push!("d.turbo_MeterRoomLeft", d.turbo_meter_room_left);
    push!("d.wallRubTimer", d.wall_rub_timer);
    push!("d.wallRubSpeedLimit", d.wall_rub_speed_limit);
    push!("d.angle", d.angle);
    push!("d.rotCurr.w", d.rot_curr_w);
    push!("d.turnAngleCurr", d.turn_angle_curr);
    push!("d.turnAnglePrev", d.turn_angle_prev);
    push!("d.turnAngleLerpVel", d.turn_angle_lerp_vel);
    push!("d.turnAngleLerpTarget", d.turn_angle_lerp_target);
    push!("d.turnWobbleAngle", d.turn_wobble_angle);
    push!("d.turnWobbleVelocity", d.turn_wobble_velocity);
    push!("d.turnWobbleTimer", d.turn_wobble_timer);
    push!("d.ampTurnState", d.amp_turn_state);
    push!("d.numFramesSpentSteering", d.num_frames_spent_steering);
    push!("d.rotationSpinRate", d.rotation_spin_rate);
    push!("d.VehFire_AudioCooldown", d.veh_fire_audio_cooldown);
    push!("d.Screen_OffsetY", d.screen_offset_y);
    push!("d.distanceFromGround", d.distance_from_ground);
    push!("d.reserved_0x40e", d.reserved_0x40e);
    push!("d.jumpSquishStretch", d.jump_squish_stretch);
    push!("d.jumpSquishStretch2", d.jump_squish_stretch2);
    push!("inst.animIndex", d.anim_index);
    push!("inst.animFrame", d.anim_frame);
    push!("inst.scale.x", d.inst_scale_x);
    push!("inst.scale.y", d.inst_scale_y);
    push!("inst.matrix.t[0]", d.inst_pos[0]);
    push!("inst.matrix.t[1]", d.inst_pos[1]);
    push!("inst.matrix.t[2]", d.inst_pos[2]);
    push!(
        "d.matrixArray",
        match d.matrix_array {
            MatrixArray::None => 0,
            MatrixArray::WheelieStart => 1,
            MatrixArray::WheelieHold => 2,
            MatrixArray::WheelieRecover => 3,
            MatrixArray::CrashFall => 4,
            MatrixArray::SquishRecover => 5,
            MatrixArray::Blasted => 6,
            MatrixArray::Jump(n) => n,
        }
    );
    push!("d.matrixIndex", d.matrix_index);
    push!("d.numWumpas", d.num_wumpas);
    push!("d.accelConst", d.accel_const);
    push!("d.turnConst", d.turn_const);
    push!("d.turboConst", d.turbo_const);
    push!("d.clockReceive", d.clock_receive);
    push!("d.hazardTimer", d.hazard_timer);
    push!("d.rainCloudEffect", d.rain_cloud_effect);
    push!("d.burnTimer", d.burn_timer);
    push!("d.squishTimer", d.squish_timer);
    push!("d.superEngineTimer", d.super_engine_timer);
    push!("d.accelTapWindowTimer", d.accel_tap_window_timer);
    push!("d.accelTapCount", d.accel_tap_count);
    push!("d.vShiftStartGuardTimer", d.v_shift_start_guard_timer);
    push!("d.vShiftWindowTimer", d.v_shift_window_timer);
    push!("d.driverRank", d.driver_rank);
    push!("d.jump_TenBuffer", d.jump_ten_buffer);
    push!("d.jump_CooldownMS", d.jump_cooldown_ms);
    push!("d.jump_CoyoteTimerMS", d.jump_coyote_timer_ms);
    push!("d.jump_ForcedMS", d.jump_forced_ms);
    push!("d.jump_InitialVelY", d.jump_initial_vel_y);
    push!("d.jump_HighJumpTimerMS", d.jump_high_jump_timer_ms);
    push!("d.jump_LandingBoost", d.jump_landing_boost);
    push!("d.numberOfJumps", d.number_of_jumps);
    push!("d.jumpMeter", d.jump_meter);
    push!("d.jumpMeterTimer", d.jump_meter_timer);
    push!("d.forcedJumpType", d.forced_jump_type);
    push!("d.buttonUsedToStartDrift", d.button_used_to_start_drift);
    push!("d.pendingDamageType", d.pending_damage_type);
    push!("d.pendingDamageReasonByte", d.pending_damage_reason);
    push!(
        "d.pendingDamageAttacker",
        d.pending_damage_attacker.map_or(-1, i64::from)
    );
    push!("d.invincibleTimer", d.invincible_timer);
    push!("d.PickupWumpaHUD.numCollected", d.pickup_wumpa_collected);
    push!("d.PickupWumpaHUD.cooldown", d.pickup_wumpa_cooldown);
    push!("d.rotCurr.x", d.rot_curr_x);
    push!("d.rotCurr.y", d.rot_curr_y);
    push!("d.rotCurr.z", d.rot_curr_z);
    push!("d.rotPrev.x", d.rot_prev[0]);
    push!("d.rotPrev.y", d.rot_prev[1]);
    push!("d.rotPrev.z", d.rot_prev[2]);
    push!("d.rotPrev.w", d.rot_prev[3]);
    matrix!("d.matrixMovingDir", d.matrix_moving_dir);
    matrix!("d.matrixFacingDir", d.matrix_facing_dir);
    push!("terrainMeta1", d.terrain_meta1);
    push!("terrainMeta2", d.terrain_meta2);
    push!("d.currentTerrain", d.current_terrain);
    push!("d.terrainFrictionTimer", d.terrain_friction_timer);
    push!("d.terrainScaledBaseSpeed", d.terrain_scaled_base_speed);
    push!("d.normalVecID", d.normal_vec_id);
    push!("d.axisRotationX", d.axis_rotation_x);
    push!("d.axisRotationY", d.axis_rotation_y);
    push!("d.forwardDir", d.forward_dir);
    v3!("d.forwardAccelVector", d.forward_accel_vector);
    push!("d.forwardAccelImpulse", d.forward_accel_impulse);
    v3!("d.accel", d.accel);
    push!("d.wheelRotation", d.wheel_rotation);
    push!(
        "d.boolFirstFrameSinceRevEngine",
        d.bool_first_frame_since_rev_engine
    );
    push!("d.quadBlockHeight", d.quad_block_height);
    push!(
        "d.distanceToFinish_checkpoint",
        d.distance_to_finish_checkpoint
    );
    push!("d.timeUntilDriftSpinout", d.time_until_drift_spinout);
    push!("d.previousFrameMultDrift", d.previous_frame_mult_drift);
    push!("d.multDrift", d.mult_drift);
    push!("d.NoInputTimer", d.no_input_timer);
    push!("d.failedBoostExhaustTimer", d.failed_boost_exhaust_timer);
    push!(
        "d.KartStates.Drifting.numFramesDrifting",
        d.num_frames_drifting
    );
    push!(
        "d.KartStates.Drifting.driftBoostTimeMS",
        d.drift_boost_time_ms
    );
    push!(
        "d.KartStates.Drifting.driftTotalTimeMS",
        d.drift_total_time_ms
    );
    push!(
        "d.KartStates.Drifting.numBoostsAttempted",
        d.num_boosts_attempted
    );
    push!(
        "d.KartStates.Drifting.numBoostsSuccess",
        d.num_boosts_success
    );
    // The exhaust fire; all zero while there is none.
    let t = d.turbo.unwrap_or_default();
    push!("turbo", d.turbo.is_some());
    push!("turboObj.fireAnimIndex", t.fire_anim_index);
    push!("turboObj.fireSize", t.fire_size);
    push!(
        "turboObj.fireDisappearCountdown",
        t.fire_disappear_countdown
    );
    push!(
        "turboObj.fireVisibilityCooldown",
        t.fire_visibility_cooldown
    );
    push!("turboInst1.alphaScale", t.alpha_scale);
    push!("turbo.hidden", t.hidden);
    push!("turboObj.fireAudioDistort", t.fire_audio_distort);
    f
}

/// `characters` are the run's drivers' characters, by `driver_id`.
fn effect_line(e: &Effect, characters: &[usize]) -> String {
    match *e {
        Effect::Sound { id, echo } => format!(" S {id} {}", echo as u8),
        Effect::Voiceline {
            id,
            driver_id,
            priority,
        } => format!(" V {id} {} {priority}", characters[driver_id as usize]),
        Effect::JogCon {
            driver_id,
            pattern,
            strength,
        } => format!(" J {driver_id} {pattern} {strength}"),
        Effect::ShockFreq { driver_id, a, b } => format!(" F {driver_id} {a} {b}"),
        Effect::ShockForce { driver_id, a, b } => format!(" G {driver_id} {a} {b}"),
        Effect::DriverCrashing { echo, volume } => format!(" C {} {volume}", echo as u8),
        // Camera state is not part of the comparison.
        Effect::CameraFireSpeedZoom { .. } => String::new(),
        // `VehFire_Audio` is patched to report the boost without its cooldown, which is the
        // listener's here.
        Effect::FireAudio { fire_level } => format!(" B {fire_level}"),
        Effect::SoundForAll { id } => format!(" S {id} 0"),
        // The fire's roar; the oracle does not run the emitter, which keeps the other loops going.
        Effect::Recycle {
            slot: audio_slot::TURBO,
            id,
            volume,
            distort,
            echo,
            ..
        } => format!(
            " R {} {volume} {distort} {}",
            id.map_or(-1, i32::from),
            echo as u8
        ),
        Effect::Recycle { .. } => String::new(),
        // The weapons are not the oracle's.
        Effect::Sound3D(..) => String::new(),
    }
}

/// The level parts the coll driver's blocks leave out.
fn extras_script(level: &Level) -> String {
    let mut s = String::from("E");
    for q in &level.quad_blocks {
        write!(s, " {} {}", q.mul_norm_vec_y, q.checkpoint_index).unwrap();
    }
    write!(
        s,
        " {} {} {}",
        level.jump_vertical_speed_cap,
        level.config_flags as i32,
        level.restart_points.len()
    )
    .unwrap();
    for p in &level.restart_points {
        write!(s, " {} {}", p.dist_to_finish, p.next_forward).unwrap();
    }
    s
}

fn tables_script() -> String {
    let mut s = String::from("K");
    for scrub in &SCRUBS {
        write!(
            s,
            " {} {} {}",
            scrub.flags, scrub.speed_limit, scrub.impact_angle
        )
        .unwrap();
    }
    s.push_str("\nT");
    for angle in 0..0x400 {
        let (sin, cos) = math::sin_cos(angle);
        write!(s, " {sin} {cos}").unwrap();
    }
    s.push_str("\nR");
    for t in &TERRAINS {
        write!(
            s,
            " {} {} {} {} {} {} {} {} {}",
            t.flags,
            t.speed_multiplier,
            t.slow_until_speed,
            t.counter_steer_ratio,
            t.turn_lean_scale,
            t.ground_friction_scale,
            t.turn_angle_scale,
            t.turn_response_scale,
            t.sound
        )
        .unwrap();
    }
    s.push('\n');
    s
}

struct Frame {
    env: Env,
    input: Input,
    /// A boost (reserves, type, fire level) before the tick: a turbo item fired.
    boost: Option<(i32, u32, i32)>,
    /// A hit (its damage type) after the tick's stages.
    hit: Option<u8>,
}

/// A kart of a run: its character, where it starts, and the inputs it is driven with.
struct Kart {
    character: usize,
    driver: Driver,
    frames: Vec<Frame>,
}

/// A run: karts placed on a track, in the thread list's order (each one's `driver_id` is its
/// place), all driven for the same ticks. The first kart's frames have the run's `env`.
struct Run {
    karts: Vec<Kart>,
}

impl Run {
    fn ticks(&self) -> usize {
        self.karts[0].frames.len()
    }

    /// The C driver's lines for tick `t`: the boosts and hits, then the tick.
    fn tick_script(&self, t: usize) -> String {
        let mut s = String::new();
        for (j, k) in self.karts.iter().enumerate() {
            let f = &k.frames[t];
            if f.boost.is_none() && f.hit.is_none() {
                continue;
            }
            writeln!(s, "P {j}").unwrap();
            if let Some((r, ty, level)) = f.boost {
                writeln!(s, "I {r} {ty} {level}").unwrap();
            }
            if let Some(h) = f.hit {
                writeln!(s, "H {h}").unwrap();
            }
        }
        let env = &self.karts[0].frames[t].env;
        write!(
            s,
            "X {} {} {} {}",
            env.elapsed_time_ms, env.elapsed_event_time, env.timer, env.end_of_race as u8
        )
        .unwrap();
        for k in &self.karts {
            let i = &k.frames[t].input;
            write!(
                s,
                " {} {} {} {} {}",
                i.buttons_held, i.buttons_tapped, i.stick_lx, i.stick_ly, i.stick_ry
            )
            .unwrap();
        }
        s.push('\n');
        s
    }
}

/// Driving habits: how the sticks and buttons change over a run.
fn frames(rng: &mut Rng, ticks: usize) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut held = 0u32;
    let (mut hop_ticks, mut hop_button) = (0, 0u32);
    let (mut lx, mut ly, mut ry) = (0x80u8, 0x80u8, 0x80u8);
    for t in 0..ticks {
        let prev = held;
        // Re-roll the pedals and the stick every few ticks.
        if rng.below(12) == 0 {
            held &= !(buttons::CROSS | buttons::SQUARE);
            match rng.below(10) {
                0..=6 => held |= buttons::CROSS,
                7 => held |= buttons::SQUARE,
                8 => held |= buttons::CROSS | buttons::SQUARE,
                _ => {}
            }
            ry = if rng.below(8) == 0 {
                rng.range(0, 255) as u8
            } else {
                0x80
            };
        }
        if rng.below(8) == 0 {
            lx = match rng.below(5) {
                0 => 0x80,
                1 => 0,
                2 => 0xff,
                _ => rng.range(0, 255) as u8,
            };
        }
        if rng.below(30) == 0 {
            ly = [0x80, 0x80, 0, 0xff, 0xf0][rng.below(5) as usize];
        }
        // Hops: held for a while, so that a landing can start a drift; the
        // other button is tapped now and then to cash in the turbo meter.
        if hop_ticks > 0 {
            hop_ticks -= 1;
            if hop_ticks == 0 {
                held &= !(buttons::L1 | buttons::R1);
            } else if rng.below(14) == 0 {
                held ^= (buttons::L1 | buttons::R1) & !hop_button;
            }
        } else if rng.below(40) < 3 {
            hop_button =
                [buttons::L1, buttons::R1, buttons::L1 | buttons::R1][rng.below(3) as usize];
            held = (held & !(buttons::L1 | buttons::R1)) | hop_button;
            hop_ticks = rng.range(2, 140);
        }
        let env = Env {
            elapsed_time_ms: 32,
            elapsed_event_time: t as i32 * 32,
            timer: t as u32,
            end_of_race: rng.below(500) == 0,
            respawns: false,
            kart_collisions: true,
            traffic_lights_timer: 0,
        };
        out.push(Frame {
            env,
            input: Input {
                buttons_held: held,
                buttons_tapped: held & !prev,
                stick_lx: lx,
                stick_ly: ly,
                stick_ry: ry,
            },
            boost: None,
            hit: None,
        });
    }
    out
}

/// A driver who floors it, hops and drifts for a long time: hard steering with
/// the hop button held, the other button tapped now and then for the boost.
fn drifter_frames(rng: &mut Rng, ticks: usize) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut held = buttons::CROSS;
    let (mut wait, mut hold, mut hop_button) = (rng.range(30, 90), 0, buttons::R1);
    let mut lx = 0xffu8;
    for t in 0..ticks {
        let prev = held;
        if hold > 0 {
            hold -= 1;
            if hold == 0 {
                held &= !(buttons::L1 | buttons::R1);
                wait = rng.range(10, 60);
            } else if rng.below(25) == 0 {
                held ^= (buttons::L1 | buttons::R1) & !hop_button;
            }
        } else if wait > 0 {
            wait -= 1;
            if wait == 0 {
                hop_button = [buttons::L1, buttons::R1][rng.below(2) as usize];
                held |= hop_button;
                hold = rng.range(40, 200);
            }
        }
        if rng.below(45) == 0 {
            lx = [0, 0xff, 0x20, 0xe0, 0x80][rng.below(5) as usize];
        }
        let env = Env {
            elapsed_time_ms: 32,
            elapsed_event_time: t as i32 * 32,
            timer: t as u32,
            end_of_race: false,
            respawns: false,
            kart_collisions: true,
            traffic_lights_timer: 0,
        };
        out.push(Frame {
            env,
            input: Input {
                buttons_held: held,
                buttons_tapped: held & !prev,
                stick_lx: lx,
                ..Input::default()
            },
            boost: None,
            hit: None,
        });
    }
    out
}

/// Turbo items fired now and then, from a generator of their own so that the runs' driving stays
/// as it was: often enough that some land on a fire that still burns.
fn add_turbo_items(rng: &mut Rng, frames: &mut [Frame]) {
    let mut t = rng.range(20, 200) as usize;
    while t < frames.len() {
        // `TURBO_ITEM_RESERVES` and its flags, with or without the juiced boost.
        let level = [0x80, 0x100][rng.below(2) as usize];
        frames[t].boost = Some((
            0x960,
            turbo_type::FREEZE_RESERVES_ON_TURBO_PAD | turbo_type::TURBO_ITEM,
            level,
        ));
        t += rng.range(20, 400) as usize;
    }
}

/// Hits now and then, from a generator of their own: mostly spins and blasts, some squishes and
/// burns, and the odd harmless one.
fn add_hits(rng: &mut Rng, frames: &mut [Frame]) {
    let mut t = rng.range(30, 150) as usize;
    while t < frames.len() {
        frames[t].hit = Some(
            [
                damage::SPIN,
                damage::SPIN,
                damage::BLAST,
                damage::BLAST,
                damage::SQUISH,
                damage::BURN,
                damage::NONE,
            ][rng.below(7) as usize],
        );
        // Sometimes again at once, onto the spin or the tumble just started.
        t += if rng.below(6) == 0 {
            rng.range(1, 8)
        } else {
            rng.range(40, 260)
        } as usize;
    }
}

fn driver_script(d: &Driver, character: usize) -> String {
    let mut s = format!("P {}\nS", d.driver_id);
    let class = CHARACTER_ENGINES[character] as usize;
    for row in META_PHYS {
        write!(s, " {}", row[class]).unwrap();
    }
    write!(s, "\nC {}\nA", d.character).unwrap();
    for n in d.anim_num_frames {
        write!(s, " {n}").unwrap();
    }
    write!(s, "\nD").unwrap();
    for (_, v) in fields(d) {
        write!(s, " {v}").unwrap();
    }
    s.push('\n');
    s
}

fn tick_line(
    d: &Driver,
    c: &Collision,
    effects: &[Effect],
    mask_grab: bool,
    characters: &[usize],
) -> String {
    let mut o = String::new();
    for (_, v) in fields(d) {
        write!(o, " {v}").unwrap();
    }
    o.push_str(" |");
    for e in effects {
        o.push_str(&effect_line(e, characters));
    }
    let s = &c.sps;
    write!(
        o,
        " | {} {} {} {} {} {}",
        s.hit_fraction,
        s.input1.hit_radius,
        s.collision.step_flags as i32,
        s.did_touch_quadblock,
        s.num_triangles_tested,
        mask_grab as u8
    )
    .unwrap();
    o
}

fn runs() -> usize {
    std::env::var("VEHICLE_TICK_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(16)
}

fn multi_runs() -> usize {
    std::env::var("VEHICLE_TICK_MULTI_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6)
}

fn pickup_runs() -> usize {
    std::env::var("VEHICLE_TICK_PICKUP_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8)
}

fn ticks() -> usize {
    std::env::var("VEHICLE_TICK_TICKS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600)
}

/// Puts `d` at `at` (game units), facing `angle`, falling: it finds the track on its own.
fn place(d: &mut Driver, at: [i32; 3], angle: i16) {
    d.pos_curr = math::Vec3 {
        x: at[0] << 8,
        y: at[1] << 8,
        z: at[2] << 8,
    };
    d.pos_prev = d.pos_curr;
    d.angle = angle;
    d.rot_curr_y = angle;
    d.rot_prev = [0, angle, 0, 0];
    d.last_valid = None;
    d.under_driver = None;
    let up = SVec3 {
        x: 0,
        y: 0x1000,
        z: 0,
    };
    d.axis_angle1_normal_vec = up;
    d.axis_angle2_normal_vec = up;
    d.axis_angle3_normal_vec = up;
    d.axis_angle4_normal_vec = up;
    d.inst_pos = vehicle::baked::inst_matrix(d).1;
}

/// Spawn points and random places on the track.
fn make_runs(level: &Level, coll: &mut Collision, rng: &mut Rng) -> Vec<Run> {
    let mut out = Vec::new();
    for i in 0..runs() {
        let character = (i * 5 + rng.below(3) as usize) % 16;
        let mut driver = Driver::new(0, character);
        driver.anim_num_frames = [30, 12, 20, 16, 24, 8, 8, 8];
        spawn(&mut driver, coll, level, 0);
        if i > 0 {
            // Somewhere else on the track, just above it, facing any way.
            let q = &level.quad_blocks[rng.below(level.quad_blocks.len() as u64) as usize];
            let (a, b) = (q.bbox.min, q.bbox.max);
            let at = |rng: &mut Rng, lo: i16, hi: i16| rng.range(lo as i32, hi as i32);
            let x = at(rng, a.x, b.x);
            let z = at(rng, a.z, b.z);
            let y = b.y as i32 + rng.range(0x10, 0x60);
            let angle = rng.range(0, 0xfff) as i16;
            place(&mut driver, [x, y, z], angle);
        }
        let mut frames = if i % 2 == 1 {
            drifter_frames(rng, ticks())
        } else {
            frames(rng, ticks())
        };
        // Every other pair of runs: one of each kind of driving gets turbo items.
        if i % 4 >= 2 {
            add_turbo_items(
                &mut Rng((0x51ce_7a3b ^ ((i as u64) << 20)) | 1),
                &mut frames,
            );
        }
        // Every third run, of either kind of driving, with or without turbo items, gets hit.
        if i % 3 == 2 {
            add_hits(
                &mut Rng((0x0b1a_57ed ^ ((i as u64) << 24)) | 1),
                &mut frames,
            );
        }
        out.push(Run {
            karts: vec![Kart {
                character,
                driver,
                frames,
            }],
        });
    }
    // A kart dropped onto a wumpa fruit, which it picks up, and maybe the ones in line with it.
    let fruit: Vec<&loader::lev::InstDef> = level
        .instances
        .iter()
        .filter(|i| i.model_id == PU_WUMPA_FRUIT)
        .collect();
    for i in 0..if fruit.is_empty() { 0 } else { pickup_runs() } {
        let f = fruit[rng.below(fruit.len() as u64) as usize];
        let character = rng.below(16) as usize;
        let mut driver = Driver::new(0, character);
        driver.anim_num_frames = [30, 12, 20, 16, 24, 8, 8, 8];
        spawn(&mut driver, coll, level, 0);
        let near = |rng: &mut Rng| rng.range(-0x30, 0x30);
        let at = [
            f.pos.x as i32 + near(rng),
            f.pos.y as i32 + rng.range(0x10, 0x40),
            f.pos.z as i32 + near(rng),
        ];
        place(&mut driver, at, rng.range(0, 0xfff) as i16);
        let mut frames = if i % 2 == 1 {
            drifter_frames(rng, ticks())
        } else {
            frames(rng, ticks())
        };
        frames.truncate(ticks().min(300));
        out.push(Run {
            karts: vec![Kart {
                character,
                driver,
                frames,
            }],
        });
    }
    // Two to four karts on the grid side by side, each driven its own way: they bump into each
    // other, some with a turbo item burning (whose bump hurts), some hit.
    for i in 0..multi_runs() {
        let n = 2 + i % 3;
        let karts = (0..n)
            .map(|j| {
                let character = rng.below(16) as usize;
                let mut driver = Driver::new(j as u8, character);
                driver.anim_num_frames = [30, 12, 20, 16, 24, 8, 8, 8];
                spawn(&mut driver, coll, level, j);
                let mut frames = if j % 2 == 1 {
                    drifter_frames(rng, ticks())
                } else {
                    frames(rng, ticks())
                };
                let seed = ((i * MAX_KARTS + j) as u64) << 20;
                add_turbo_items(&mut Rng((0x7e2b_90c1 ^ seed) | 1), &mut frames);
                if (i + j) % 3 == 2 {
                    add_hits(&mut Rng((0x3d5f_a417 ^ seed) | 1), &mut frames);
                }
                Kart {
                    character,
                    driver,
                    frames,
                }
            })
            .collect();
        out.push(Run { karts });
    }
    out
}

/// `PU_WUMPA_FRUIT`
const PU_WUMPA_FRUIT: i32 = 2;

/// The most karts a run has (the C driver's `MAX_KARTS`).
const MAX_KARTS: usize = 4;

/// A copy of a reference source with `edits` applied, for the places where
/// ctr-native cannot be compared with the port as it is. Each edit must match
/// exactly once, so a changed reference is noticed. The copy goes next to the C
/// driver; the reference itself is left alone. Returns the copy's path.
fn patched(source: &str, edits: &[(&str, &str)]) -> Option<std::path::PathBuf> {
    let path = support::reference_dir().join(source);
    let Ok(mut text) = std::fs::read_to_string(&path) else {
        support::missing_reference(&path);
        return None;
    };
    for (old, new) in edits {
        assert_eq!(
            text.matches(old).count(),
            1,
            "{source} changed in the reference; update this patch: {old}"
        );
        text = text.replace(old, new);
    }
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "patched_{}",
        Path::new(source).file_name()?.to_str()?
    ));
    std::fs::write(&out, text).unwrap();
    Some(out)
}

/// A copy of a source of `game/Vehicle` (see [`patched`]), which finds its header again.
fn patched_vehicle(file: &str, edits: &[(&str, &str)]) -> Option<std::path::PathBuf> {
    let header = format!(
        "#include \"{}\"",
        support::reference_dir()
            .join("game/Vehicle/VehCommon.h")
            .display()
    );
    let mut edits = edits.to_vec();
    edits.push(("#include \"VehCommon.h\"", &header));
    patched(&format!("game/Vehicle/{file}"), &edits)
}

/// `VehFire.c` with `VehFire_Audio` reporting the boost (`TestFireAudio` in the C driver) instead
/// of playing it within its cooldown: the port leaves the cooldown to the listener, so the
/// driver's `VehFire_AudioCooldown` stays as the rest of the tick leaves it.
fn veh_fire_without_audio_cooldown() -> Option<std::path::PathBuf> {
    patched_vehicle(
        "VehFire.c",
        &[(
            "\tif (audioDriver->VehFire_AudioCooldown != 0)\n\t{\n\t\treturn;\n\t}\n",
            "\t{\n\t\tvoid TestFireAudio(int fireLevel);\n\t\tTestFireAudio(speed_cap);\n\t\treturn;\n\t}\n",
        )],
    )
}

/// `VehPhysProc.c` with the one retail behaviour ctr-native loses restored: at
/// `gasClearSteerFlags` it clears the reverse-steer latches in
/// `actionsFlagSetNext`, but `gasDone` then overwrites that with the unmasked
/// copy. (Retail has one register for both; the port follows retail.)
fn retail_veh_phys_proc() -> Option<std::path::PathBuf> {
    patched_vehicle(
        "VehPhysProc.c",
        &[(
            "actionsFlagSetNext = actionsFlagSetCopy & ~(ACTION_REVERSE_STEER_LEFT | ACTION_REVERSE_STEER_RIGHT);",
            "actionsFlagSetCopy &= ~(ACTION_REVERSE_STEER_LEFT | ACTION_REVERSE_STEER_RIGHT);",
        )],
    )
}

/// `COLL.c` with `ScrubImpact`'s LLV0 light matrix loaded with the identity
/// before it is used. Retail uses whatever the renderer last left in the GTE
/// (and the rest of the tick overwrites it, too); the port passes
/// `scrub::IDENTITY_LIGHT_MATRIX` instead.
fn coll_with_identity_light_matrix() -> Option<std::path::PathBuf> {
    patched(
        "game/COLL.c",
        &[(
            "internal Vec3 CollMoved_ScrubImpact_GteLLV0(s32 x, s32 y, s32 z)\n{\n",
            "internal Vec3 CollMoved_ScrubImpact_GteLLV0(s32 x, s32 y, s32 z)\n{\n\tCTC2(0x1000, 8);\n\tCTC2(0, 9);\n\tCTC2(0x1000, 10);\n\tCTC2(0, 11);\n\tCTC2(0x1000, 12);\n",
        )],
    )
}

#[test]
fn needs_disc_needs_reference_matches_reference_on_tracks() {
    let driver_c = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference/tick.c");
    let (Some(proc_c), Some(coll_c), Some(fire_c)) = (
        retail_veh_phys_proc(),
        coll_with_identity_light_matrix(),
        veh_fire_without_audio_cooldown(),
    ) else {
        return;
    };
    let Some(exe) = build_driver(
        &driver_c,
        "vehicle_tick",
        &[
            coll_c.to_str().unwrap(),
            "game/COLL/COLL_InstanceQuery.c",
            "game/Vehicle/VehCalc.c",
            "game/Vehicle/VehFrame.c",
            fire_c.to_str().unwrap(),
            "game/Vehicle/VehTurbo.c",
            "game/Vehicle/VehPickState.c",
            "game/Vehicle/VehStuckProc.c",
            "game/MixRNG/MixRNG.c",
            "game/231/RB_Player.c",
            "game/231/RB_Fruit.c",
            "game/Vehicle/VehAfterColl.c",
            proc_c.to_str().unwrap(),
            "game/Vehicle/VehPhysGeneral.c",
            "game/PROC.c",
            "game/UI/UI_Meter.c",
            "game/MATH/MATH_2_FastSqrt.c",
            "game/MATH/MATH_0_Sin.c",
            "game/Vector.c",
            "game/Vehicle/VehPhysForce.c",
            "game/Vehicle/VehPhysCrash.c",
            "game/Vehicle/VehPhysJoystick.c",
        ],
    ) else {
        return;
    };
    let Some(mut b) = common::open_bigfile() else {
        return;
    };

    // The two sides must name the driver fields identically, in the same order.
    let names = run_reference(&exe, "N\n");
    let probe = Driver::new(0, 0);
    let rust_names: Vec<&str> = fields(&probe).iter().map(|(n, _)| *n).collect();
    assert_eq!(names.len(), 1);
    assert_eq!(
        names[0].split(' ').collect::<Vec<_>>(),
        rust_names,
        "the driver fields differ between the C and Rust test drivers"
    );

    let mut rng = Rng(0x7d1c_e5a9_0b13_4f65);
    // (ticks, ticks airborne, slams, mask grabs, drove into reverse, wall rubs, jumps, froze,
    // drifting, spinning, spin winding down, spin stopping, boosted by a drift,
    // fire burning, fire hidden by a new boost, on a turbo pad, turbo item boosting,
    // turbo item fired onto a burning fire, tumbling, hit with the fire burning, hit in the air,
    // hit in a power slide, hit while spinning or tumbling, karts in company, bumping, hurt by a bump,
    // fruit picked up)
    let mut totals = [0u32; 27];

    for id in LevelId::DINGO_CANYON.0..=LevelId::TURBO_TRACK.0 {
        let idx = BigIndex::level(LevelId(id), Lod::OnePlayer, LevFile::Lev);
        let file = b.big.read(&mut b.disc, idx.get()).unwrap();
        let dram = DramFile::parse(&file).unwrap();
        let level = Level::parse(&dram).unwrap();

        // The scratchpad and the GTE carry over from run to run, in both.
        // (Spawning searches the level on a scratchpad of its own.)
        let runs = make_runs(&level, &mut Collision::default(), &mut rng);
        let mut script = describe_level(&level);
        script.push_str(&extras_script(&level));
        script.push('\n');
        script.push_str(&tables_script());
        script.push_str(&baked_script());
        script.push_str(&instances_script(&level));
        writeln!(script, "W {}", own_collision()).unwrap();
        for run in &runs {
            writeln!(script, "M {}", run.karts.len()).unwrap();
            for k in &run.karts {
                script.push_str(&driver_script(&k.driver, k.character));
            }
            for t in 0..run.ticks() {
                script.push_str(&run.tick_script(t));
            }
        }
        let reference = run_reference(&exe, &script);
        let total = starts_line(&runs, runs.len());
        assert_eq!(
            reference.len(),
            total,
            "level {id}: the C driver printed {} lines for {total} kart ticks",
            reference.len()
        );

        // Rust side, with the same carried-over collision state: the C driver
        // starts with a zeroed scratchpad. Each place in the thread list has its own
        // (the C driver's are its one, unless `own_collision`).
        let mut collisions: Vec<Collision> = (0..MAX_KARTS).map(|_| Collision::default()).collect();
        // `sdata->randomNumber`, which the C driver starts at 0 for every level, and the bump
        // sounds' timing, which it keeps for the level too.
        let mut random_number = 0;
        let mut feedback = Feedback::default();
        let mut line = 0;
        let mut failures = 0;
        for (r, run) in runs.iter().enumerate() {
            let n = run.karts.len();
            let mut ds: Vec<Driver> = run.karts.iter().map(|k| k.driver.clone()).collect();
            let characters: Vec<usize> = ds.iter().map(|d| d.character as usize).collect();
            // The pickups are as they were placed at every run's start, in both.
            let mut objects = instance::Objects::new(&level, &dram, Default::default());
            'ticks: for t in 0..run.ticks() {
                let env = &run.karts[0].frames[t].env;
                let mut effects: Vec<Vec<Effect>> = vec![Vec::new(); n];
                for (j, k) in run.karts.iter().enumerate() {
                    if let Some((reserves, ty, level)) = k.frames[t].boost {
                        totals[17] += ds[j].turbo.is_some() as u32;
                        fire::increment(&mut ds[j], reserves, ty, level, &mut effects[j]);
                    }
                }
                let results = {
                    let mut racers: Vec<Racer> = ds
                        .iter_mut()
                        .zip(collisions.iter_mut())
                        .zip(effects.iter_mut())
                        .zip(&run.karts)
                        .map(|(((driver, coll), effects), k)| Racer {
                            driver,
                            coll,
                            input: &k.frames[t].input,
                            effects,
                        })
                        .collect();
                    start_tick(&mut racers, &mut random_number);
                    tick_all(
                        &mut racers,
                        &mut [],
                        &level,
                        env,
                        &mut Pickups(&mut objects),
                        &mut feedback,
                    )
                };
                for (j, k) in run.karts.iter().enumerate() {
                    let Some(hit) = k.frames[t].hit else {
                        continue;
                    };
                    let d = &mut ds[j];
                    let air = d.actions_flag_set & vehicle::actions::TOUCH_GROUND == 0;
                    totals[19] += d.turbo.is_some() as u32;
                    totals[20] += air as u32;
                    totals[21] += (d.phys_state == PhysState::PowerSlide) as u32;
                    totals[22] += matches!(
                        d.phys_state,
                        PhysState::SpinFirst
                            | PhysState::SpinLast
                            | PhysState::SpinStop
                            | PhysState::Tumble
                    ) as u32;
                    vehicle::pick::new_state(d, hit, &mut effects[j]);
                }
                for (d, effects) in ds.iter_mut().zip(effects.iter_mut()) {
                    after_logic(d, env, effects);
                    vehicle::wumpa::hud_tick(d, true, effects);
                }
                let objects_now = objects_line(&objects);

                for j in 0..n {
                    let d = &ds[j];
                    let mask_grab = results[j].mask_grab;
                    let mut got = tick_line(d, &collisions[j], &effects[j], mask_grab, &characters);
                    if j == 0 {
                        // After the effects: before the scratchpad's ` | `.
                        let at = got.rfind(" | ").unwrap();
                        got.insert_str(at, &objects_now);
                    }
                    let want = reference[line].trim_end();
                    line += 1;

                    totals[0] += 1;
                    totals[1] += (d.actions_flag_set & vehicle::actions::TOUCH_GROUND == 0) as u32;
                    totals[2] += (d.phys_state == PhysState::SlamWall) as u32;
                    totals[3] += mask_grab as u32;
                    totals[4] += (d.speed_approx < -0x100) as u32;
                    totals[5] += (d.wall_rub_timer != 0) as u32;
                    totals[6] += (d.actions_flag_set & vehicle::actions::JUMP_STARTED != 0) as u32;
                    totals[7] += (d.phys_state == PhysState::FreezeVShift) as u32;
                    totals[8] += (d.phys_state == PhysState::PowerSlide) as u32;
                    totals[9] += (d.phys_state == PhysState::SpinFirst) as u32;
                    totals[10] += (d.phys_state == PhysState::SpinLast) as u32;
                    totals[11] += (d.phys_state == PhysState::SpinStop) as u32;
                    totals[12] +=
                        (d.phys_state == PhysState::PowerSlide && d.num_boosts_success > 0) as u32;
                    totals[13] += d.turbo.is_some() as u32;
                    totals[14] += d
                        .turbo
                        .is_some_and(|t| t.hidden && t.fire_visibility_cooldown > 0)
                        as u32;
                    totals[15] +=
                        (d.step_flag_set & vehicle::step_triggers::TURBO_PAD_MASK != 0) as u32;
                    totals[16] += (d.actions_flag_set & vehicle::actions::TURBO_ITEM != 0) as u32;
                    totals[18] += (d.phys_state == PhysState::Tumble) as u32;
                    totals[23] += (n > 1) as u32;
                    totals[24] +=
                        (d.actions_flag_set & vehicle::actions::HUMAN_HUMAN_COLLISION != 0) as u32;
                    totals[25] += (d.pending_damage_type != 0) as u32;
                    totals[26] += (j == 0 && !objects_now.is_empty()) as u32;

                    // A scratchpad that the drivers share holds what the last of their searches
                    // left, not any one driver's: then only the drivers and effects are compared.
                    let shared = n > 1 && own_collision() & 1 == 0;
                    let tail = |l: &str| {
                        if shared {
                            l.rsplit_once(" | ").map_or(l, |(a, _)| a).to_owned()
                        } else {
                            l.to_owned()
                        }
                    };
                    if tail(got.trim_start()) != tail(want.trim_start()) {
                        failures += 1;
                        if failures <= 2 {
                            let names: Vec<&str> = fields(d).iter().map(|(n, _)| *n).collect();
                            let rust: Vec<&str> = got.trim_start().split(' ').collect();
                            let c: Vec<&str> = want.trim_start().split(' ').collect();
                            let first = (0..names.len()).find(|&i| rust.get(i) != c.get(i));
                            eprintln!(
                                "level {id}, run {r} ({n} karts), kart {j} (character {}), tick {t}: MISMATCH at {}\n  rust: {}\n  ref:  {}",
                                run.karts[j].character,
                                first.map_or("the effects or scratchpad".to_owned(), |i| format!(
                                    "{} (rust {}, ref {})",
                                    names[i], rust[i], c[i]
                                )),
                                got,
                                want
                            );
                        }
                        break 'ticks; // later ticks of this run would only repeat the divergence
                    }
                }
            }
            // After a mismatch, skip this run's remaining C lines.
            line = starts_line(&runs, r + 1);
        }
        eprintln!(
            "level {id}: {} runs, {} kart ticks, {failures} runs diverge",
            runs.len(),
            total
        );
        assert_eq!(
            failures, 0,
            "level {id}: {failures} runs differ from the reference"
        );
    }
    eprintln!(
        "total (ticks, airborne, slam, mask grab, reverse, wall rub, jump, v-shift freeze, drift, spin, spin end, spin stop, drift boost, fire, fire popped, turbo pad, turbo item, item onto a fire, tumble, hit with fire, hit in the air, hit sliding, hit spinning or tumbling): {totals:?}"
    );
    assert!(
        totals[1] > 0 && totals[2] > 0 && totals[5] > 0 && totals[6] > 0,
        "the runs do not cover airborne, slams, wall rubs and jumps: {totals:?}"
    );
    // Spinning out is compared when a run happens to reach it, but deliberately not required: it
    // is rare in random driving and matters little for the cups.
    assert!(
        totals[8] > 0 && totals[12] > 0,
        "the runs do not cover drifting and drift boosts: {totals:?}"
    );
    // The fire: lit, fed again while it burns (the pop), a turbo item's boost and its end.
    // Turbo pads are counted but not required: random driving finds them on some tracks only.
    assert!(
        totals[13] > 0 && totals[14] > 0 && totals[16] > 0 && totals[17] > 0,
        "the runs do not cover the exhaust fire and turbo items: {totals:?}"
    );
    // Hits on a kart that is busy: boosting, in the air, sliding, already spinning or tumbling.
    assert!(
        totals[18] > 0 && totals[19..23].iter().all(|&n| n > 0),
        "the runs do not cover hits in every state: {totals:?}"
    );
    // Karts in company: bumping, and hurt by a bump into a kart whose turbo item burns.
    assert!(
        totals[24] > 0 && totals[25] > 0,
        "the runs do not cover bumps and the damage of a bump: {totals:?}"
    );
    assert!(
        totals[26] > 0,
        "the runs do not pick up wumpa fruit: {totals:?}"
    );
}

/// The first C output line of run `r` (the runs print a line per kart per tick).
fn starts_line(runs: &[Run], r: usize) -> usize {
    runs[..r.min(runs.len())]
        .iter()
        .map(|run| run.ticks() * run.karts.len())
        .sum()
}

/// `VEHICLE_TICK_OWN_COLLISION`: which of the scratchpad (1) and the GTE (2) the C drivers keep
/// one each of, as the port's karts do (3), rather than sharing the one as in retail (0).
///
/// By default each has a GTE of its own (2): retail's hazard wobble reads a rotation matrix that
/// another kart's stages left in the GTE, which the port does not reproduce (see
/// `docs/notes/DEVIATIONS.md`). The scratchpad is shared, as in retail; the port's own per kart
/// gives the same drivers.
fn own_collision() -> u8 {
    std::env::var("VEHICLE_TICK_OWN_COLLISION")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2)
}

/// The level's instances and the hitboxes that are theirs (`J`).
fn instances_script(level: &Level) -> String {
    let mut s = format!("J {}", level.instances.len());
    for i in &level.instances {
        let (p, sc) = (i.pos, i.scale);
        write!(
            s,
            " {} {} {} {} {} {} {} {}",
            i.model_id, i.flags as i32, p.x, p.y, p.z, sc.x, sc.y, sc.z
        )
        .unwrap();
    }
    let mut links = Vec::new();
    for n in &level.bsp {
        if let loader::lev::BspKind::Leaf { hitboxes, .. } = &n.kind {
            for h in hitboxes {
                if let Some(i) = h.instance {
                    links.push((h.offset, i));
                }
            }
        }
    }
    write!(s, " {}", links.len()).unwrap();
    for (offset, i) in links {
        write!(s, " {offset} {i}").unwrap();
    }
    s.push('\n');
    s
}

/// The level's objects where the C driver has their `LInC`: the wumpa fruit. The other models
/// give 1, as those without one do.
struct Pickups<'a>(&'a mut instance::Objects);

impl vehicle::search::Instances for Pickups<'_> {
    fn touch(&mut self, instance: usize, driver: &mut Driver, sps: &coll::Scratchpad) -> i32 {
        if self.0.fruit.iter().any(|f| f.instance == instance) {
            self.0.hit(instance, driver, sps.input1.model_id)
        } else {
            1
        }
    }
}

/// The objects that are not as they were placed, as the C driver prints them.
fn objects_line(objects: &instance::Objects) -> String {
    let mut s = String::new();
    for f in &objects.fruit {
        if f.sim.collected {
            write!(s, " O {} 0", f.instance).unwrap();
        }
    }
    s
}

/// The animation tables (`G`), as authored: the C driver bakes them with `Vector_BakeMatrixTable`.
fn baked_script() -> String {
    let mut s = String::from("G");
    for index in 1..20u8 {
        let array = match index {
            1 => MatrixArray::WheelieStart,
            2 => MatrixArray::WheelieHold,
            3 => MatrixArray::WheelieRecover,
            4 => MatrixArray::CrashFall,
            5 => MatrixArray::SquishRecover,
            6 => MatrixArray::Blasted,
            n => MatrixArray::Jump(n),
        };
        let entries = vehicle::baked::entries(array).unwrap_or(&[]);
        write!(s, " {}", entries.len()).unwrap();
        for e in entries {
            for v in e.offset.iter().chain(&e.rot).chain(&e.scale) {
                write!(s, " {v}").unwrap();
            }
        }
    }
    s.push('\n');
    s
}
