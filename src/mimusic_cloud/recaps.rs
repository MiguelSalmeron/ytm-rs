use super::{Cloud, StatsLoadError, short_stats_err};
use crate::recaps::{Entry, Tops, Window, closed};
use crate::stats::{self, DeviceFilter};

fn failure(error: anyhow::Error) -> StatsLoadError {
    StatsLoadError::Failed(short_stats_err(&error))
}

impl Cloud {
    pub fn recap_account(&self) -> Option<String> {
        self.tokens.lock().ok()?.as_ref().map(|t| t.user_id.clone().unwrap_or_default())
    }

    pub async fn recap_archive(&self, mut publish: impl FnMut(Option<Entry>) -> bool) -> Result<(), StatsLoadError> {
        if !self.signed_in() {
            return Err(StatsLoadError::SignedOut);
        }
        let (tz, today) = stats::local_today();
        let text = self.rpc_text("stats_bounds", &stats::bounds_params(DeviceFilter::All, false)).await.map_err(failure)?;
        let bounds = stats::parse_bounds(&text).map_err(StatsLoadError::Failed)?;
        for window in closed(today, &tz, &bounds) {
            let body = stats::summary_params(window.dates(), false, DeviceFilter::All);
            let text = self.rpc_text("stats_summary", &body).await.map_err(failure)?;
            let summary = stats::parse_summary(&text).map_err(StatsLoadError::Failed)?;
            if !publish(window.eligible(&summary).then_some(Entry { window, summary })) {
                break;
            }
        }
        Ok(())
    }

    pub async fn recap_tops(&self, window: &Window) -> Result<Tops, StatsLoadError> {
        if !self.signed_in() {
            return Err(StatsLoadError::SignedOut);
        }
        let (songs, artists) = tokio::try_join!(
            self.stats_top("song", window.dates(), false, DeviceFilter::All),
            self.stats_top("artist", window.dates(), false, DeviceFilter::All),
        )
        .map_err(failure)?;
        Ok(Tops { songs, artists })
    }
}
