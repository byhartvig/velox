//! Media keys + macOS Now Playing: play/pause/next/previous from the keyboard, Control Center
//! or headphones control the tab that's playing (or last played).

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSString};
use objc2_media_player::{
    MPMediaItemPropertyArtist, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
    MPNowPlayingPlaybackState, MPRemoteCommandCenter, MPRemoteCommandEvent,
    MPRemoteCommandHandlerStatus,
};
use std::ptr::NonNull;

pub enum MediaAction {
    Toggle,
    Play,
    Pause,
    Next,
    Previous,
}

pub const TOGGLE_JS: &str = r#"(() => { const m=[...document.querySelectorAll('video,audio')];
  const playing=m.find(e=>!e.paused && !e.ended); if (playing) { playing.pause(); return 'paused'; }
  const cand=m.filter(e=>e.readyState>0).sort((a,b)=>(b.currentTime||0)-(a.currentTime||0))[0];
  if (cand) { cand.play(); return 'playing'; } return 'none'; })()"#;
pub const PLAY_JS: &str = "(() => { const m=[...document.querySelectorAll('video,audio')].filter(e=>e.readyState>0)[0]; if (m) m.play(); })()";
pub const PAUSE_JS: &str = "document.querySelectorAll('video,audio').forEach(e=>e.pause())";
/// Uses the site's own next / previous controls (YouTube, Spotify web, SoundCloud…)
pub const NEXT_JS: &str = r#"(() => { const b=document.querySelector('.ytp-next-button,[data-testid=control-button-skip-forward],.skipControl__next,[aria-label*="Next" i]'); if (b) b.click(); })()"#;
pub const PREV_JS: &str = r#"(() => { const b=document.querySelector('.ytp-prev-button,[data-testid=control-button-skip-back],.skipControl__previous,[aria-label*="Previous" i]'); if (b) b.click(); else document.querySelectorAll('video,audio').forEach(e=>e.currentTime=0); })()"#;

fn handler(action: fn() -> MediaAction) -> RcBlock<dyn Fn(NonNull<MPRemoteCommandEvent>) -> MPRemoteCommandHandlerStatus> {
    RcBlock::new(move |_e: NonNull<MPRemoteCommandEvent>| {
        crate::app::on_media_command(action());
        MPRemoteCommandHandlerStatus::Success
    })
}

/// Registers handlers once at startup.
pub fn install() {
    unsafe {
        let center = MPRemoteCommandCenter::sharedCommandCenter();
        let _ = center.togglePlayPauseCommand().addTargetWithHandler(&handler(|| MediaAction::Toggle));
        let _ = center.playCommand().addTargetWithHandler(&handler(|| MediaAction::Play));
        let _ = center.pauseCommand().addTargetWithHandler(&handler(|| MediaAction::Pause));
        let _ = center.nextTrackCommand().addTargetWithHandler(&handler(|| MediaAction::Next));
        let _ = center.previousTrackCommand().addTargetWithHandler(&handler(|| MediaAction::Previous));
    }
}

/// Shows the playing tab in Control Center / Now Playing.
pub fn set_now_playing(title: Option<(&str, &str)>) {
    unsafe {
        let center = MPNowPlayingInfoCenter::defaultCenter();
        match title {
            Some((t, site)) => {
                let keys: [&NSString; 2] = [MPMediaItemPropertyTitle, MPMediaItemPropertyArtist];
                let v1 = NSString::from_str(t);
                let v2 = NSString::from_str(site);
                let vals: [&AnyObject; 2] = [v1.as_ref(), v2.as_ref()];
                let dict: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&keys, &vals);
                center.setNowPlayingInfo(Some(&dict));
                center.setPlaybackState(MPNowPlayingPlaybackState::Playing);
            }
            None => {
                center.setPlaybackState(MPNowPlayingPlaybackState::Paused);
            }
        }
    }
}
