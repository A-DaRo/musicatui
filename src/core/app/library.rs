use super::*;

/// Every sidebar row with what it needs; `App::library_rows` is the filtered list.
pub(crate) fn library_row_requirements() -> &'static [(LibraryTarget, Requirement)] {
  &[(LibraryTarget::Stats, Requirement::None)]
}

impl App {
  /// The sidebar rows the active source can serve.
  pub(crate) fn library_rows(&self) -> Vec<LibraryTarget> {
    library_row_requirements()
      .iter()
      .filter(|(_, needs)| self.availability(*needs).is_available())
      .map(|(target, _)| *target)
      .collect()
  }

  /// Where the selected row sits among the rows offered now; the top row when it is hidden.
  pub(crate) fn library_cursor(&self) -> usize {
    self
      .library_rows()
      .iter()
      .position(|row| *row == self.view.library_selected)
      .unwrap_or(0)
  }

  /// Open a library sidebar section: the whole Enter consequence of a
  /// library row (fetches, route pushes, bookkeeping), so every frontend
  /// fires the same sequence through `Action::OpenLibrary`.
  pub fn open_library_section(&mut self, target: LibraryTarget) {
    match target {
      LibraryTarget::Friends => {
        self.push_navigation_stack(RouteId::Friends, ActiveBlock::Friends);
        // Load friend code + friends list on first open (or if empty)
        if self.friend_code.is_none() {
          self.dispatch(IoEvent::GetFriendCode);
        }
        if self.friends.is_empty() && !self.friends_loading {
          self.dispatch(IoEvent::GetFriends);
        }
        self.last_friends_refresh_at = std::time::Instant::now();
      }
      LibraryTarget::Stats => {
        self.reload_stats();
        self.push_navigation_stack(RouteId::Stats, ActiveBlock::Stats);
      }
    }
  }

  pub(crate) fn reload_stats(&mut self) {
    self.stats_loading = true;
    self.display_revisions.bump(DisplayDomain::Stats);
    self.dispatch(IoEvent::LoadListeningStats(self.stats_period));
  }

  pub(crate) fn stats_loading(&self) -> bool {
    self.stats_loading
  }

  /// Cycling periods quickly can race two loads; only the response for the
  /// currently selected period lands.
  pub(crate) fn land_listening_stats(&mut self, period: RecapPeriod, stats: StatsData) {
    if self.stats_period != period {
      return;
    }
    self.stats_data = Some(stats);
    self.stats_loading = false;
    self.display_revisions.bump(DisplayDomain::Stats);
  }

  pub(crate) fn fail_listening_stats(&mut self) {
    self.stats_loading = false;
    self.display_revisions.bump(DisplayDomain::Stats);
  }

  /// The period is written before the fetch: the result handler only accepts
  /// data for the current period.
  pub(crate) fn set_stats_period(&mut self, period: RecapPeriod) {
    self.stats_period = period;
    self.stats_data = None;
    self.reload_stats();
  }

  pub(crate) fn cycle_stats_period(&mut self, forward: bool) {
    let period = if forward {
      self.stats_period.next()
    } else {
      self.stats_period.prev()
    };
    self.set_stats_period(period);
  }
}
