# Local network services

A Xerox workstation of the 1980s found its boot files, file servers, time
and names on the Ethernet. Dunnock can be that Ethernet. In a machine's
Settings > Network, choose **Local network services** as the Ethernet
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
| Pup boot server | Alto, Dolphin, Dorado (3 Mb), 8010, 6085 (EFTP) | The 3 Mb machines serve microcode and boot files from the selected or bundled folder. Dorado also accepts individual overrides. The 10 Mb machines answer EFTP `bootFileSend` (244b) from the boot file table. |
| XNS boot server | 8010, 6085 | The Ethernet ("6") boot: Boot protocol SimpleRequest/SimpleData, a boot file by its 48-bit number in 512-byte pages, germs with their checksum set as BootSmash did. |
| Pup File server | all | Pup FTP (socket 3: Retrieve, Store, Enumerate, New-Enumerate, Delete) and LookupFile (61b) over the shared folders. |
| Grapevine | 8010, 6085 | RSPoll and the registration server enquiries: authenticates the one user given, and answers which host holds each file server's registry. |
| Names and time | 8010, 6085 (always on) | Pup host numbers for the workstation (over XNS socket 9 and 10 Mb Pup address translation), name and address lookup, the time (from the machine's clock setting, Pacific time), gateway information. |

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

## The Dorado Pup boot file table

In Connectivity, select Local network services and enable the Pup boot
server. Each `pup NUMBER FILE` row replaces one octal boot file number
in the selected folder. The first row for a number wins. The rest of
the folder, including Breath of Life and NetExec, stays available.
Choose a file on this computer or type a shared name. An enabled share
can supply boot files even when Pup FTP is off.

NetExec lists each file by its leaf name without the `!version`.
An EFTP request sends the file intact. An Initial microcode request
uses the number plus 3000 octal and skips the .eb overhead page.
For an example see [Cedar on the Dorado](dorado-software.md#cedar).

## The boot file table (8010, 6085)

One line per boot file:

- `xns NUMBER FILE`: the 48-bit XNS boot file number, in hexadecimal.
- `pup NUMBER FILE`: the EFTP boot file number, in octal.

`FILE` is a file of a shared folder, written as Cedar writes it
(`[Cyan]<Cedar6.1>Top>DLion.germ`, highest version unless one is given), or
a path on this computer. The table starts with Cedar 6.1's, which the
"Cedar 6.1" button puts back:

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
user = CedarUser.pa
password = cedar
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
