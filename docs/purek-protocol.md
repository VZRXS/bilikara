# Pure K rooms: what the receiver and its codes do

`rust-runtime/src/dlna/purek/` is written from this page alone. The first part holds what was seen, each
fact under its source. The second part holds what nobody has seen confirmed: our own choices, and what is
accepted because earlier versions accepted it, each with its reason. When a real room or our own receiver
shows more, add it to the first part and correct the second. Never copy from another client.

## What was seen

### The vendor's page

A code at home is `http://conn.dolphinstar.cn/Remote?url=http://<IPv4>:<port>&token=<token>&name=<name>`.
The page behind it (`http://conn.dolphinstar.cn/pages/tele/simple/dest/app.min.js`) registers the phone at
the receiver from the browser:

- `POST <url>/_urn:schemas-upnp-org:service:ConnectionManager_control`. The path stands behind the whole
  address of the code.
- `Content-Type: text/xml;charset="utf-8"`
- `SOAPACTION: "urn:schemas-upnp-org:service:ConnectionManager:1#SetDeviceAuthorization"`
- A SOAP 1.1 envelope whose body is `SetDeviceAuthorization` in the namespace
  `urn:schemas-upnp-org:service:ConnectionManager:1` with `DeviceIP`, `Token` and `Enable`, in this order.
  `Enable` is always `1`.
- The page lets the receiver fill in `DeviceIP`.
- It has no call that withdraws a registration, no keep-alive and no announcement.

### Our own receiver

DpsPlayer 5.2.0.2 on Windows:

- `description.xml` is at the root of `<url>`.
- A device that is not registered gets `204 No Content` with a small HTML page for
  `GET /description.xml`. A registered one gets the UPnP description.
- `DeviceIP` may be the literal IPv4 address of the sender.
- A successful registration answers with a SOAP response that carries a `Uuid` element
  (`dlna_policy::pairing_uuid`).
- After Disconnect, which sends `Enable` `0`, the same phone registers and connects again with the same code.
  Whether the receiver acts on that call was not looked at.

### A code from a real room

Read from the screen of one venue, values masked:
`http://wx.chunk.cn/projection/login?bill_id=<UUID>&place_code=<3 digits>&projection_url=<184 characters>`

- `projection_url` is standard base64 without the `=` at its end. It holds
  `http://conn.dolphinstar.cn/Remote?url=http://<IPv4>:<port>&token=<token>&name=纯K-<place>&appid=<32 hex digits>`,
  with `://`, `:` and the UTF-8 name unescaped.
- `token` is eight lower-case hex digits, `-`, four lower-case hex digits. A code at home has the same shape.
- `name` is the room, `place_code` its number.
- The code is UTF-8; the scanner hands over text.
- The address has no path. No code with one was seen.

## Not confirmed by what was seen

**Withdrawal.** Disconnect sends the registration once more with `Enable` `0`. The vendor's page never does
that, and our own receiver has not confirmed it yet; only the name of the argument suggests it. The call
therefore goes out once, and its answer decides nothing.

**Time limit.** The withdrawal waits two seconds for its answer (`RELEASE_TIMEOUT`). A LAN answers within
milliseconds, and TCP sends a lost first packet again after one second (RFC 6298, 2.1), so one loss is
covered. Longer than that, a person takes the press on Disconnect for lost.

**A connection without a request.** Before the first request the Host opens one TCP connection to the
receiver and closes it again, to learn within two seconds whether this network leads there. The vendor's page
does not do that. A server has to take a client that leaves without a word, but no real receiver has shown it.

**An address with a path.** The registration and `description.xml` both lie below it, because the vendor's
page puts its path behind the whole address. For a receiver that discovery found there is no such address:
its description is read where it was found, and the registration goes to the root.

**A room without a name** is called by its place number, or else `KTV`. The page shows the name as it is,
so a word of one language does not fit.

**More than was seen is accepted.** No venue can be visited for a test, and a refusal there could not be
repaired on the spot. What is accepted beyond the codes above gives nobody more rights: the address stays a local one, and
unknown or repeated fields are refused.

| Where | Accepted without having been seen |
| --- | --- |
| Links of the vendor (`qr.rs`) | https, any port, any case and `/` at the end of the path |
| Fields (`qr.rs`) | escaped values; a venue without `bill_id`; `appid` at home; no `name` |
| `projection_url` (`qr.rs`) | `=` at the end; the URL alphabet of base64 |
| `name` (`qr.rs`) | GBK; `+` for a space |
| Address in both codes (`qr.rs`) | a path; a query, which is dropped |
| Address in a venue (`qr.rs`) | shared and link-local IPv4; no port; a host name, after a person has confirmed it |
| A code at home without `url` (`qr.rs`) | the only fitting receiver that discovery found |
| Answer of a venue to a registration (`session.rs`) | 200 without `Uuid`; the next description decides |
| Link that is shown and copied (`static/ktv-scanner.js`) | https; one `/` behind the path of a venue |
| Text that is scanned or pasted (`static/ktv-scanner.js`) | the link of a receiver without `http://` |

## To confirm the withdrawal

On our own receiver, from one computer that is not registered yet:

1. `GET /description.xml`. Expected: `204`, the state before.
2. Register with `Enable` `1`. Expected: `200` with `Uuid`.
3. Read again. Expected: `200` with the description.
4. Send the same call with `Enable` `0`. Note status, body and how long the answer takes.
5. Read again. `204` confirms the withdrawal; `200` means that the receiver ignores it.

Registering again afterwards works (first part). Move the result into the first part.
