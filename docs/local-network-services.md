# Local network services

A Xerox workstation of the 1980s found its boot files, file servers, time
and names on the Ethernet. Dunnock can be that Ethernet. In a machine's
Settings > Connectivity, choose **Local network services** as the Ethernet
attachment; the cards for the services then appear under it. With "Not
attached" or a Dodo NetHub the machine sees none of them, and the cards are
hidden.

Each machine has its own services, kept in its own configuration (the
`[localnet]` section of its `.cfg`), so two machines can share different
folders or answer different boot files. A service reaches the machine when
its Ethernet is Local network services and the service is turned on in its
cards; a shared folder also needs its own "On" box.

Machines that had their own Pup boot and file servers before this have
them moved into their `[localnet]` section the first time the library is
opened, with the Ethernet set to Local network services.

None of this changes how the machine boots: the microcode, PROMs and boot
paths are the real ones, and they ask the network exactly as they asked
the PARC and Xerox networks. A machine boots from its disk the same way
whether the services are on or off.

## The services

| Service | Machines | What it answers |
|---|---|---|
| Pup boot server | Alto, Dolphin, Dorado (3 Mb), 8010, 6085, 6085-II (EFTP) | The 3 Mb machines serve the Pup rows and an optional numbered folder. The 10 Mb machines answer EFTP `bootFileSend` (244b) from the boot file table. |
| XNS boot server | 8010, 6085, 6085-II | The Ethernet ("6") boot: Boot protocol SimpleRequest/SimpleData, a boot file by its 48-bit number in 512-byte pages, germs with their checksum set as BootSmash did. |
| Pup File server | all | Pup FTP (socket 3: Retrieve, Store, Enumerate, New-Enumerate, Delete) and LookupFile (61b) over the shared folders. |
| Grapevine | all | RSPoll and registration enquiries. Authenticates enabled accounts and locates file servers. |
| Names and time | 8010, 6085, 6085-II (always on) | Pup host numbers for the workstation (over XNS socket 9 and 10 Mb Pup address translation), name and address lookup, the time (from the machine's clock setting, Pacific time), gateway information. |

On the 10 Mb machines every server name in the shared folders table is a
Pup host of its own (Cyan is 5#1#, Ivy 5#2#, ...), so `[Cyan]<Cedar6.1>`
and `[Ivy]<CedarUser>` are different servers as they were at PARC. On the
3 Mb machines the one built-in host answers every name, so volumes there
are told apart by name alone.

## Shared folders

Each row of the Pup File server table is a folder on this computer, shown
as a volume of a server: `/tmp/a` shared as `[Cyan]<TEST1>` makes
`/tmp/a/b/c.txt` `[Cyan]<TEST1>b>c.txt`. Leave the server empty for
Dunnock's own name. Names match without regard to case, as on an IFS.

- **Plain folders** are served by their own file names. A file named
  `name!N` is version N of `name`; writing a file makes the next version.
  Dates are the files' modification times.
- **Archive exports** (a folder with `MANIFEST.tsv`, as in the Cedar 6.1
  kit) are served as the archive describes them, read-only: every version,
  the original dates, authors and types, and the title-case names from
  `dircase/<folder>.tsv` (or `dircase.tsv` inside the folder), so
  `top/dlion.germ!9` is `[Cyan]<Cedar6.1>Top>DLion.germ!9`.

## Grapevine accounts

Under **Connectivity → Local network services → Grapevine**, enable
**Grapevine registration server**. Click **+** for each account, check
**On** and enter the full name (for example `CedarUser.pa`) and password.
Select a row and click **−** to remove it. The first enabled row for a
name wins. Grapevine folds ASCII case in both names and passwords.

Passwords are masked in Settings and stored in plain text in this
machine's configuration. Each row uses `account.1.on`, `account.1.user`
and `account.1.password` in `[localnet]`, then `account.2.on` and so on.
Earlier `user` and `password` settings appear as one row. Editing the table
converts them to numbered entries. The registration service can run
independently of boot and FTP. Add writable home folders separately
under **Pup File server**.

## Network boot presets

1. In **Connectivity → Local network services → Boot server** open
   **Network boot presets**. Hover over a choice to see its mirror command
   or the instructions for supplying your own files.
   The [catalogue](../scripts/boot-presets.txt) contains the same paths and
   numbers used by the GUI, CLI and [mirror tool](../scripts/parc-mirror.py).
2. Run the command from the source tree with Python 3.9 or later. For
   example, `python3 scripts/parc-mirror.py -o archive --preset 1132-cedar61`
   fetches Dorado Bootstrap, Initial, the EtherBoot loader and the files
   requested by both Net Executives. To mirror full trees run
   `python3 scripts/parc-mirror.py -o archive --preset 1132-cedar61 cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts`.
   Selections include subdirectories from the museum's file catalogue.
   Use `--shallow` for one level or `--match '*.germ!*'` for a filename filter.
   Rerunning verifies existing downloads. Files retain original names,
   versions and dates. The museum omits IFS access lists, so the mirror sets
   files read-only and records the author, type, size, date and SHA-256.
3. Add an enabled volume in **Pup File server**, e.g. server `Cyan`, volume
   `Cedar6.1`, folder `archive/Cyan/Cedar6.1`. A volume also identifies
   its mirror root for local boot dependencies. Only explicitly shared
   volumes reach FTP. Dolphin and Dorado also accept the root directly
   under **System** (`localnet.archive_dir`) for offline startup.
4. Choose the preset to add its editable rows. Stock mappings with the
   same protocol and number switch to the selected OS. Custom rows take
   precedence. Enable Pup boot or XNS boot as needed. Enable FTP separately
   for guest file transfers. The CLI equivalent is
   `--net local --set localnet.pup_boot=true --set localnet.boot_preset=1132-cedar61`
   with the same share or mirror root. Explicit boot rows take priority.
   A `<Boot>` entry requires your own file in a volume named Boot or a
   replacement via **Choose file**. The 6085 and 6085-II presets use
   Xerox's XNS number ranges and require additional media.

### Pup boot on Alto, Dolphin and Dorado

Each `pup NUMBER FILE` row overrides a number in the optional boot folder.
The first row for a number wins. Dunnock reads the Breath of Life words
from the archived EtherBoot.mesa source.

NetExec lists each file by its leaf name without the `!version`.
An EFTP request sends the file intact. An Initial microcode request
uses the number plus 3000 octal and skips the .eb overhead page.
For an example see [Cedar on the Dorado](dorado-software.md#cedar).

## The boot file table (8010, 6085, 6085-II)

One line per boot file:

- `xns NUMBER FILE`: the 48-bit XNS boot file number, in hexadecimal.
- `pup NUMBER FILE`: the EFTP boot file number, in octal.

`FILE` is a file of a shared folder, written as Cedar writes it
(`[Cyan]<Cedar6.1>Top>DLion.germ`, highest version unless one is given), or
a path on this computer. Choose **Network boot presets → Cedar 6.1** on the 8010 to add these entries.

```text
xns AA000001 [Cyan]<Cedar6.1>Top>CedarEtherInitialDLion.db
xns AA000008 [Cyan]<Cedar6.1>Top>CedarDLion.db
xns AA000010 [Cyan]<Cedar6.1>Top>DLion.germ
pup 5060     [Cyan]<Cedar6.1>Top>BasicCedarDLion.pb   (and 5200-5207)
```

## Cedar 6.1 on the 8010 with only Dunnock

With the Cedar 6.1 kit (`Cedar61.7z`) unpacked, share its archive folders
and the user folder:

| On | Server | Volume | Folder |
|---|---|---|---|
| ✓ | Cyan | Cedar6.1 | `parcnet/fs/archive/cedar6.1` |
| ✓ | Cyan | CedarChest6.1 | `parcnet/fs/archive/cedarchest6.1` |
| ✓ | Cyan | CedarFonts | `parcnet/fs/archive/cedarfonts` |
| ✓ | Cyan | Fonts | `parcnet/fs/archive/fonts-recon` |
| ✓ | Ivy | CedarUser | any writable folder |

Turn on the XNS and Pup boot servers, the Pup File server and Grapevine
(user `CedarUser.pa`, password `cedar`). The machine: 8010, 1536 KW memory,
16K control store, clock 40 years back, Ethernet Local network services.
No parcnet or NetHub is needed.

From the command line, with the services in a configuration file of its
own (`cedar.cfg`):

```text
[localnet]
pup_boot = true
xns_boot = true
file_server = true
file_share.1.server = Cyan
file_share.1.name = Cedar6.1
file_share.1.dir = parcnet/fs/archive/cedar6.1
(file_share.2 to .5 the same way)
grapevine = true
account.1.on = true
account.1.user = CedarUser.pa
account.1.password = cedar
```

```sh
dunnock -config cedar.cfg --type 8010 --hd Cedar61-DLion-q2040.img \
  --memory 1536 --set system.control_store=16 --tod -40y --net local
```

Single settings can also be given for one run, such as
`--set localnet.grapevine=true`.

- **From the disk:** log in as `CedarUser.pa` / `cedar`; answer the
  personal profile question with Return (twice); the CommandTool comes up,
  and `ls [Cyan]<Cedar6.1>Top>D*` lists the files from Cyan.

  ![Cedar 6.1 listing Cyan through Dunnock's file server](img/8010-cedar61-localnet.png)

- **Net boot of the Installer:** boot from the alternate Ethernet with N
  held (`--boot alternate-ethernet`, hold N until the maintenance panel
  passes 0812). Dunnock sends the Initial and Cedar microcode and the germ
  by XNS boot, then BasicCedar by EFTP; log in, and Iago runs with the
  pseudo servers set as the kit's README says.

  ![Iago, net-booted from Dunnock alone](img/8010-cedar61-netboot-iago.png)

- **A full install on a blank disk:** after the net boot above, `create
  user World` in Iago (not formatted before, no password, VM 16000 pages)
  formats and verifies the disk, writes the microcode, germ and boot files
  from Cyan, and boots the new Cedar volume, which then brings over the
  release (`BringOver`) from Cyan by FTP. Tested on a blank q2040 pack.

  ![The new Cedar volume bringing over its fonts from Cyan](img/8010-cedar61-netboot-install.png)

## Logging

`DUNNOCK_NETLOG=1` prints each service's work to the standard error
(lookups, logins, transfers); `DUNNOCK_NETLOG=2` adds every frame.
