-- Quit on mouse movement, but only once the player has settled: mpv reports a
-- move the moment its fullscreen window appears under the cursor, which would
-- end the screensaver before it began. Exit code 4 tells aerial to stop.
--
-- The delay counts from the first frame on screen, not from start-up: the
-- window can take seconds to appear (GPU init), and a timer started earlier
-- would already have run out when that first move arrives.
local armed = false
mp.register_event("playback-restart", function()
	if armed then return end
	armed = true
	mp.add_timeout(1.5, function()
		mp.add_forced_key_binding("MOUSE_MOVE", "aerial-quit-on-move", function()
			mp.commandv("quit", "4")
		end)
	end)
end)
