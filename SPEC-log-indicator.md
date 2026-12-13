## Session log indicator (merge into docs/design.md, session log section)

- A tab with a session log running in any of its panes shows a 7 px red dot right of its title.
  It pulses (opacity 1.0 to 0.3 and back, 1 s period, GPUI `with_animation`, capped at 20 fps)
  and exists only while a pane logs, so idle windows schedule no frames.
- Pane headers (split layouts) show the same dot static for each logging pane.
- Tooltip and accessible label (role Image): "Session is being logged to <file>" (`log.indicator`);
  the folder until the writer has created the file.
- Reduced motion: at startup Rift reads `SPI_GETCLIENTAREAANIMATION` ("Show animations in Windows")
  and sets `App::set_reduce_motion`; all GPUI animations then render static. A change of the
  Windows setting applies on the next start.
