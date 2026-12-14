//! SDL mappings of pads that gilrs's own database misses: it matches a pad's GUID whole, driver
//! version included, where SDL would fall back to the vendor and product. gilrs reads
//! `SDL_GAMECONTROLLERCONFIG` when Bevy builds it, and Bevy keeps gilrs to itself, so they go in
//! there, before whatever the player set: of two lines for a GUID the last is kept.

/// One per line, SDL's format.
const MAPPINGS: &str = "\
030000005e0400008e02000014010000,Xbox 360 Controller,a:b0,b:b1,back:b9,dpdown:b12,dpleft:b13,dpright:b14,dpup:b11,guide:b10,leftshoulder:b4,leftstick:b6,lefttrigger:a2,leftx:a0,lefty:a1~,rightshoulder:b5,rightstick:b7,righttrigger:a5,rightx:a3,righty:a4~,start:b8,x:b2,y:b3,platform:Mac OS X,
";

const VAR: &str = "SDL_GAMECONTROLLERCONFIG";

/// # Safety
/// Sets an environment variable: no other thread may be running.
pub unsafe fn install() {
    let all = MAPPINGS.to_string() + &std::env::var(VAR).unwrap_or_default();
    // SAFETY: the caller's.
    unsafe { std::env::set_var(VAR, all) };
}
