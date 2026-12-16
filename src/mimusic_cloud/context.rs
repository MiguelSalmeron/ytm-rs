//! Listen-event play context for MIMUSIC `listen_events`.
//!
//! `context_type` is `"playlist"` or `"album"` (same strings as presence /
//! last_session). Artist, song, and radio-without-a-list sources stay null.

use crate::model::Target;

/// Map the queue's source + display name into listen_events columns.
///
/// Empty names become `None`. Unknown / artist / song sources → all null.
pub fn listen_event_context(
    source: Option<&Target>,
    context_name: Option<String>,
) -> (Option<String>, Option<String>, Option<String>) {
    let name = context_name.filter(|s| !s.trim().is_empty());
    match source {
        Some(Target::Playlist(id)) => (Some("playlist".into()), Some(id.clone()), name),
        Some(Target::Album(id)) => (Some("album".into()), Some(id.clone()), name),
        _ => (None, None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_with_name() {
        let (t, id, name) = listen_event_context(
            Some(&Target::Playlist("PL123".into())),
            Some("Late Night Mix".into()),
        );
        assert_eq!(t.as_deref(), Some("playlist"));
        assert_eq!(id.as_deref(), Some("PL123"));
        assert_eq!(name.as_deref(), Some("Late Night Mix"));
    }

    #[test]
    fn playlist_without_name_keeps_type_and_id() {
        let (t, id, name) = listen_event_context(Some(&Target::Playlist("VLliked".into())), None);
        assert_eq!(t.as_deref(), Some("playlist"));
        assert_eq!(id.as_deref(), Some("VLliked"));
        assert!(name.is_none());
    }

    #[test]
    fn album_with_name() {
        let (t, id, name) = listen_event_context(
            Some(&Target::Album("MPREb_abc".into())),
            Some("Disintegration".into()),
        );
        assert_eq!(t.as_deref(), Some("album"));
        assert_eq!(id.as_deref(), Some("MPREb_abc"));
        assert_eq!(name.as_deref(), Some("Disintegration"));
    }

    #[test]
    fn blank_name_becomes_null() {
        let (_, _, name) =
            listen_event_context(Some(&Target::Playlist("PL1".into())), Some("   ".into()));
        assert!(name.is_none());
    }

    #[test]
    fn artist_and_song_and_none_are_null() {
        for source in [
            None,
            Some(Target::Artist("UCxx".into())),
            Some(Target::Song(crate::model::Track {
                id: "vid".into(),
                title: "T".into(),
                ..Default::default()
            })),
        ] {
            let (t, id, name) = listen_event_context(source.as_ref(), Some("ignored".into()));
            assert!(t.is_none(), "{source:?}");
            assert!(id.is_none());
            assert!(name.is_none());
        }
    }

    #[test]
    fn list_mix_id_stays_playlist() {
        // RDAMPL… is a list's Start mix; still typed as a playlist.
        let (t, id, _) = listen_event_context(
            Some(&Target::Playlist("RDAMPLPL123".into())),
            Some("Mix".into()),
        );
        assert_eq!(t.as_deref(), Some("playlist"));
        assert_eq!(id.as_deref(), Some("RDAMPLPL123"));
    }
}
