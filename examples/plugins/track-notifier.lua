-- track-notifier: show a "Now playing" toast and a playbar segment on every track change.
--
-- Install (single file; see PLUGINS.md for config path rules):
--   cp track-notifier.lua "${XDG_CONFIG_HOME:-$HOME/.config}/musicatui/plugins/"
-- Then restart musicatui.

musicatui.on("track_change", function(pb)
  if pb and pb.track then
    local artists = table.concat(pb.track.artists, ", ")
    musicatui.notify("Now playing: " .. pb.track.name .. " - " .. artists, 4)
    musicatui.set_playbar(pb.track.name)
  else
    -- Nothing playing: clear our playbar segment.
    musicatui.set_playbar(nil)
  end
end)

musicatui.on("start", function()
  musicatui.log("track-notifier loaded (api version " .. musicatui.api_version .. ")")
end)
