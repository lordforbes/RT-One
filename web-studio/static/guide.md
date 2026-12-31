# User guide

This is for the people who run the station day to day. Installing and updating are covered in the README.

## Getting started

1. Open the studio's address in Chrome, Edge, Firefox or Safari. At the local address, the browser warns about the certificate the first time, because the server made it itself. Choose to continue.
2. Sign in with your studio account. An administrator makes these in the RT One window, under **Configuration > Remote control**.
3. You land on **On air**. You can look at everything straight away. To change what is playing, click **Take control**.

What you can do depends on your account. If a button is grey or missing, ask your administrator for that permission.

## On air

The top shows what is playing, how long is left, and what comes next. The time left turns red for the last 15 seconds.

**Take control** opens the live link to RT One. Only one person can have it at a time. Click **Release control** when you finish. Closing the page releases it too.

- **Next:** go to the next item now.
- **Pause** and **Stop:** listeners hear silence, so you are asked first.
- **Automation:** RT One runs the station by itself.
- **Skip intro, Loop intro, Ignore mix out, Hook:** these change how the current item plays.
- **Repeat:** play the current item again.
- **Lock queue:** nobody can change the queue until it is unlocked.

### The queue

- With control, drag an item to a new place, or use the arrows. This works for the first 20 items.
- **Play next** moves an item to the top.
- **Remove** needs a second click, so that nothing disappears by accident.
- **Played** lists what has already aired.

### The library

Choose songs, jingles, playlists or commercials, then search. **Preview** plays in your browser only, not on air. **Play next** and **Add to end** put the item in the queue. For a playlist, **Replace queue** clears the queue first.

### Colours

The stripe beside an item shows what it is. Songs take a colour from their style, and the style's name is written in the same colour. The top of the screen takes the colour of the song that is playing. Red is used for being live and for anything that stops or deletes. Choose the look you prefer under **Station > Colours**. It is remembered in that browser.

## Station

- **Switches** turn encoders, commercials, scheduled playlists and events on or off for the whole station, at once. If there are none, an administrator needs to run `07-actions.sh` on the server.
- **Status** shows how many encoders are streaming and whether the logger is recording.
- **Your action sets** are shortcuts made in RT One.

## Sound and microphone

Take control first.

- **Listen** plays the station in your browser.
- **Open microphone** asks the browser for permission. You are not on air yet: watch the meter and set the level.
- **Talk on air** puts you live. The top bar turns red. Click again to stop.
- **Stop talking and play next** ends your link and starts the next item.

Wear headphones and tick **I'm wearing headphones**. Without them, your microphone can pick up the station.

### Recording a voice link

Click **Record** under Sound and mic, or **Record voice** in a playlist. Nothing goes on air while you record. Listen back, record again if you like, then use it. Links can be up to 10 minutes long.

## Playlists

1. Choose a playlist, or click **New**. While you edit it, it is reserved for you. If somebody else has it open, you can only view it.
2. Click a row, then add songs, jingles, commercials, notes or voice links from the right. They go in after that row.
3. Drag rows into order.
4. Open the line under the name to set the start time, dates, days and options.
5. Click **Save**.

- **Random song** and **Random jingle** are slots that RT One fills by its rotation rules. **Fill random slots** draws them now, so you can see the result.
- **Templates** are patterns for new playlists.
- Deleted playlists go to the **Bin** first. Deleting from there is permanent.

## Songs

- **Upload songs** takes WAV, MP3, FLAC, OGG, M4A and AAC files. Artist and title come from the file name, so name files `Artist - Title.mp3`. Check them afterwards.
- Click a song to edit its details, the days and hours it may play, and its cue points. To set a cue point, play the song and set it from where it is.
- **Export as CSV** downloads the list for a spreadsheet.

The demo songs that come with RT One have no audio, so they can't be previewed or played.

## Schedule

This shows the playlists, commercials and events due on any day. Playlists can be opened from here. Commercials and events are edited in the RT One window.

## RT One window

This is the complete program, for commercials, events, encoder settings, the cart wall, the mix editor and all settings. It asks for the server's own `rtone` password, not your studio password. Everybody who opens it shares one screen and one mouse pointer. It is only available on the station's own network, not at the outside address.

## News

An AI model on your own network writes short links about the artists being played.

1. Set your instructions, model and sources on the right, then **Save settings**.
2. Click **Assistant off** to switch it on.
3. Read each item. Fix anything that is wrong, listen to it, then approve it.

A line starting with **Check** means that something in the item isn't in its sources, or is sensitive. AI can state wrong things confidently, so leave approval on unless you accept that risk.

## Messages

Chat with whoever else is using the studio or RT One's phone app.

## When something goes wrong

- **The audio file is missing:** the song's file isn't on the server. Upload it.
- **Somebody else has control:** wait, or ask that person to release it.
- **The queue is locked:** click **Lock queue** to unlock it.
- **Can't reach the studio server:** check your network or VPN. The page reconnects by itself.
- **A newer version is ready:** save your work, then click **Reload**.
- **Your Cloudflare sign-in has ended:** reload the page and sign in again. This only happens at the outside address.
- **This file is too large to send from outside:** upload it from the station network.
- **Too many wrong passwords:** wait a minute before trying again. At the outside address it can be ten minutes.
- **No sound from Listen or the microphone:** take control first, and check that the browser may use sound and the microphone on this page.
- **A message in French:** RT One's own server writes in French. The studio translates the messages it knows. Send any others to your administrator.
