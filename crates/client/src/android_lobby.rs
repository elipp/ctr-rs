//! Keeps the phone awake while we are in a lobby (`MainActivity.java`'s `inLobby`): its Wi-Fi from
//! saving power, as between beacons the radio sleeps otherwise and the others' packets wait for
//! it, and its screen on, without which the Wi-Fi lock doesn't hold and the app may be frozen.

use bevy::prelude::*;

use crate::lobby::Lobby;

pub struct AndroidLobbyPlugin;

impl Plugin for AndroidLobbyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, keep_awake);
    }
}

fn keep_awake(lobby: Res<Lobby>, mut told: Local<bool>) {
    let open = lobby.is_open();
    if *told == open {
        return;
    }
    // (Set even if the call fails, or it would fail again each frame.)
    *told = open;
    if let Err(why) = crate::android_activity::call_bool(jni::jni_str!("inLobby"), open) {
        warn!("Keeping the phone awake: {why}");
    }
}
