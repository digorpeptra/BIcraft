# In a browser and on a phone

The app also runs in a browser, with the same drawing and the same figures. There is nothing to install for the person
who reads.

## Look at a report on your computer

```sh needs-app
bicraft-cli view Sales.pbix --open
```

The browser opens on the report (without a browser, open the address the command prints), and the page follows the file: save it in another program and the page changes. This
page reads; it does not edit. Ctrl+C ends it.

| Option | Does |
|---|---|
| `--port N` | a fixed port |
| `--data-root DIR` | the folder of the data files, for a project saved without its rows |
| `--lang TAG` | the language |
| `--play 20s` | the pages turn by themselves |
| `--read-only` | nothing on the page takes a click |

Only your computer can open this address. For other people, use a server.

## Read a report from a server

Open the address you were given; it looks like `https://bi.example.com/w/sales/view/`. Your slicers, filters and place
are yours alone, and nothing you click changes the report. An editor also gets the whole ribbon
([share a report](guide/share.md)).

Export to PDF, Print and Export data give you the file as a download, if the report allows it.

Some views have an address of their own. Take the address the browser shows, which ends with `/app/`, and add:

| Add | To |
|---|---|
| `?report=Shop.pbix` | open that report of a server, when you may only read |
| `?embed=1` | show the report alone, without the bars around it |
| `?embed=1&page=Overview` | the same, opened on that page |
| `?embed=1&tabs=0` | the same, without the page tabs |
| `?play=20s` | turn the pages, for a screen on a wall |

## On a phone

![A page read on a phone](images/phone/reading.png) ![Names chosen in the filters](images/phone/filters.png) ![The reports of a server](images/phone/home.png)

- **The page is laid out again** in one column, unless its author made [a layout for the phone](guide/phone.md). The
  button at the top gives the page as on a computer.
- **Touch a visual** to see it over the whole screen, and slide a finger along it to read its values.
- **Filters** are pills under the first figure. The button of the sheet shows the page's first figure with your
  choice before you apply it.
- **Reports**, at the bottom, lists the other reports you may open; pin the ones you use.
- **Share** copies the address of the report, without any password or token: whoever opens it signs in first.
- **Two fingers** bring the page nearer, one moves it and it glides on when you let go, a swipe turns it, and turning
  the phone keeps your place.

## Keys and screen readers

The keys are [those of the app](desktop.md#keys), except **New**, which is Alt+N. The browser may keep some for itself,
such as F6 or Alt. Screen readers get the report in words: its pages, its visuals and their values.

## Several tabs, and a page left open

- Open as many pages of a server as you like: one that is behind another tab reads its report again when you come
  back to it.
- A file open in a tab behind the one you look at is read again as soon as somebody else saves it.
- If the server restarts, a file opens again by itself. Changes you had not saved are offered back when the server
  [keeps them](recovery.md); if it does not, the tab says that they are lost.

## Limits

- The browser needs WebAssembly, and WebGL 2 or WebGPU: any recent Chrome, Edge, Firefox or Safari has them.
- It was tried on Chromium with simulated fingers, not on a real phone.
- A file is saved on the server, not on your computer; there is no **Connect to server** in a browser.
- On a computer, the browser has no list of a server's reports: someone who may only read sees the one that is open there, or
  the one the address names. A phone lists them by itself.

How the browser app is built and served: [one interface, two shells](dev/interface.md#one-interface-two-shells). For a server:
[start it](server/README.md), [every setting](server/settings.md).
