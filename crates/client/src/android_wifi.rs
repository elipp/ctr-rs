//! Keeps Android's Wi-Fi from saving power while we are in a lobby: between beacons the radio
//! sleeps otherwise, and the others' packets wait for it (`MainActivity.java`'s `holdWifi`).

use bevy::prelude::*;

use crate::lobby::Lobby;

pub struct AndroidWifiPlugin;

impl Plugin for AndroidWifiPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, hold);
    }
}

fn hold(lobby: Res<Lobby>, mut held: Local<bool>) {
    let open = lobby.is_open();
    if *held == open {
        return;
    }
    // (Set even if the call fails, or it would fail again each frame.)
    *held = open;
    if let Err(why) = crate::android_activity::call_bool(jni::jni_str!("holdWifi"), open) {
        warn!("Wi-Fi lock: {why}");
    }
}
