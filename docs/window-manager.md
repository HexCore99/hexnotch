# Window Manager

Turn on **Settings → Window Manager → Enable Window Manager**. Smart is the default mode. Windows 11 can show its own layout bar over the notch. To use just the notch, select **Multitasking**, expand **Snap windows**, and turn off the option that shows layouts when dragging a window to the top of the screen. Keep Snap windows enabled to retain edge snapping. HexNotch leaves these Windows preferences unchanged.

## Arrange a window

1. Drag a resizable window by its title bar toward the notch on the target display.
2. Keep holding the mouse button and move over a zone in a layout. The desktop preview shows the proposed positions. Pause over either arrow to browse additional layouts.
3. Scroll to resize a split in five percentage point steps, or hold **Shift** and move the pointer to adjust it continuously. Move horizontally for columns and vertically for rows.
4. Release to place the window. Press **Esc** during the drag to cancel. Choose **Save Changes** to keep a modified split for future drops. You can also save the latest adjustment from the notch's Window Manager panel.

| Mode | What happens after a drop |
| --- | --- |
| Smart | Fills other zones with suggested windows from that display. Before releasing, pause over an app below the layouts to cycle through alternatives. |
| Manual | Offers windows for each remaining zone in turn. Choose **Done** to leave some zones empty. |
| Automatic | Starts managing eligible windows on that display. Start each display with its own drop. When zones fill up, HexNotch splits a large enough zone or stacks windows in an existing zone. |

In Automatic mode, drag a tiled window away from the picker to detach it. Drag it back to the notch to rejoin. Minimizing a window lets adjacent split zones use its space until it returns. Freeform zones keep their boundaries. Switching modes or turning the feature off stops tracking the arrangement and leaves windows in place.

Open the tiled rectangle icon on the expanded notch to switch between stacked windows or restore a workspace. **Settings → Shortcuts** lets you assign **Window Manager**, **Next window in stack**, and **Previous window in stack**. These shortcuts start unassigned.

## Layouts and workspaces

- For a split layout, select a zone, choose **Columns** or **Rows**, and drag the divider.
- For a freeform layout, draw a rectangle, move it, or resize it from the lower right corner. Zones may overlap. In the drag picker, hover the left edge of the numbered app button to target an obscured zone.
- Name and save the layout. Each layout supports up to 12 zones. Saving with an existing name updates that layout. Deleting an override of a built-in preset reveals the original preset.
- Save a workspace to remember windows across displays. On each display HexNotch captures the active arrangement, or the eligible visible windows if no arrangement is active. Executable paths and window titles are stored in local settings. Reuse a name to update a workspace.
- Each workspace can optionally launch missing applications. This starts the executable. Opening a specific document, browser tab or application session depends on the app. If multiple windows could match, choose one or skip it.
- If a saved display is unavailable, review the numbered preview and choose **Apply temporary layout** or **Cancel**. The saved workspace stays intact.

Use **Excluded apps** to leave an executable alone. Non-resizable windows, dialogs, detected games and fullscreen apps are skipped. Some windows enforce their own minimum dimensions or refuse placement. In that case, try a larger zone.
