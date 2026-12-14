-- Quit on mouse movement, but only once the player has settled: mpv reports a
-- move the moment its fullscreen window appears under the cursor, which would
-- end the screensaver before it began. Exit code 4 tells aerial to stop.
mp.add_timeout(1.5, function()
	mp.add_forced_key_binding("MOUSE_MOVE", "aerial-quit-on-move", function()
		mp.commandv("quit", "4")
	end)
end)
