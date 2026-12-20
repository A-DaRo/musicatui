//! The five views the sidebar lists, and how the app moves between them.
//!
//! Views are not a stack: a digit key or a sidebar click replaces the view, so the navigation
//! stack holds at most Home, the view, and the sub-views opened inside it (Playlist Detail, a
//! preview, a dialog). Back (Esc, or the back key outside a text field) closes the top sub-view;
//! on a view's own screen it returns to Home; on Home it does nothing, and the back key then asks
//! whether to quit.

use super::*;

/// One of the views in the sidebar, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
  Home,
  Search,
  Queue,
  Player,
  Playlists,
  ListenBrainz,
}

impl View {
  /// Every view, in sidebar order.
  pub const ALL: [View; 6] = [
    View::Home,
    View::Search,
    View::Queue,
    View::Player,
    View::Playlists,
    View::ListenBrainz,
  ];

  /// The digit key that switches to this view.
  pub fn digit(self) -> char {
    match self {
      View::Home => '1',
      View::Search => '2',
      View::Queue => '3',
      View::Player => '4',
      View::Playlists => '5',
      View::ListenBrainz => '6',
    }
  }

  /// The view a digit key switches to.
  pub fn from_digit(c: char) -> Option<View> {
    View::ALL.into_iter().find(|view| view.digit() == c)
  }

  /// The name the sidebar shows.
  pub fn title(self) -> &'static str {
    match self {
      View::Home => "Home",
      View::Search => "Search",
      View::Queue => "Queue",
      View::Player => "Player",
      View::Playlists => "Playlists",
      View::ListenBrainz => "ListenBrainz",
    }
  }

  /// The route of the view's own screen.
  pub fn route_id(self) -> RouteId {
    match self {
      View::Home => RouteId::Home,
      View::Search => RouteId::Search,
      View::Queue => RouteId::PlayQueue,
      View::Player => RouteId::Player,
      View::Playlists => RouteId::Playlists,
      View::ListenBrainz => RouteId::ListenBrainz,
    }
  }

  /// The view whose own screen is this route; `None` for sub-views and overlays.
  pub fn of_route(id: &RouteId) -> Option<View> {
    View::ALL.into_iter().find(|view| view.route_id() == *id)
  }
}

impl App {
  /// The view the sidebar highlights: the nearest view screen under the sub-views on top.
  pub fn current_view(&self) -> View {
    self
      .navigation_stack
      .iter()
      .rev()
      .find_map(|route| View::of_route(&route.id))
      .unwrap_or(View::Home)
  }

  /// Switches to a view: the stack becomes Home plus that view's screen, with its focus block.
  /// Search takes focus in its results when it has any, in the query banner otherwise.
  pub fn switch_view(&mut self, view: View) {
    let block = match view {
      View::Home => ActiveBlock::Home,
      View::Search if self.multi_search_has_results() => ActiveBlock::SearchResultBlock,
      View::Search => ActiveBlock::Input,
      View::Queue => ActiveBlock::PlayQueue,
      View::Player => ActiveBlock::Player,
      View::Playlists => ActiveBlock::Playlists,
      View::ListenBrainz => ActiveBlock::ListenBrainz,
    };
    if view == View::Queue {
      self.discard_preview();
    }
    // A track preview belongs to the Player view: any switch ends it.
    self.close_player_preview();
    // Close any open find chooser when changing views.
    self.player_find = None;
    if view == View::Search {
      self.view.input_context = InputContext::GlobalSearch;
    }
    self.navigation_stack.clear();
    self.navigation_stack.push(Route {
      id: RouteId::Home,
      active_block: ActiveBlock::Home,
      hovered_block: ActiveBlock::Home,
    });
    if view != View::Home {
      self.navigation_stack.push(Route {
        id: view.route_id(),
        active_block: block,
        hovered_block: block,
      });
    }
    self.display_revisions.bump(DisplayDomain::Route);
    if view == View::Home {
      self.refresh_home_playlists();
    }
    if view == View::ListenBrainz
      && matches!(
        self.listenbrainz.auth,
        LbAuthState::Unknown | LbAuthState::LoggedOut { .. }
      )
    {
      self.request_listenbrainz_refresh(true);
    }
  }

  /// Back: closes the top sub-view, or returns from a view to Home. Returns false on Home's own
  /// screen, where there is nothing to go back to.
  pub fn go_back(&mut self) -> bool {
    let top = self.get_current_route().id.clone();
    if top == RouteId::PlayQueue {
      self.discard_preview();
    }
    if top == RouteId::Player {
      self.close_player_preview();
    }
    if self.navigation_stack.len() > 1 {
      self.pop_navigation_stack();
      if self.get_current_route().id == RouteId::Home {
        self.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
      }
      return true;
    }
    if top != RouteId::Home {
      self.switch_view(View::Home);
      return true;
    }
    if self.get_current_route().active_block != ActiveBlock::Home {
      self.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
      return true;
    }
    false
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn switching_views_never_stacks_them() {
    let mut app = App::default();
    for view in [
      View::Search,
      View::Queue,
      View::Player,
      View::Playlists,
      View::Search,
    ] {
      app.switch_view(view);
      assert_eq!(app.current_view(), view);
      assert_eq!(app.navigation_depth(), 2);
    }
    app.switch_view(View::Home);
    assert_eq!(app.navigation_depth(), 1);
    assert_eq!(app.current_view(), View::Home);
  }

  #[test]
  fn back_closes_a_sub_view_then_returns_home_then_stops() {
    let mut app = App::default();
    app.switch_view(View::Playlists);
    app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
    assert_eq!(app.current_view(), View::Playlists);
    assert!(app.go_back());
    assert_eq!(app.get_current_route().id, RouteId::Playlists);
    assert!(app.go_back());
    assert_eq!(app.current_view(), View::Home);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
    assert!(!app.go_back());
  }

  #[test]
  fn digits_map_to_views_in_sidebar_order() {
    let digits: String = View::ALL.iter().map(|view| view.digit()).collect();
    assert_eq!(digits, "123456");
    assert_eq!(View::from_digit('4'), Some(View::Player));
    assert_eq!(View::from_digit('6'), Some(View::ListenBrainz));
    assert_eq!(View::from_digit('7'), None);
  }
}
