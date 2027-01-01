# Get Apps: search, categories and an app page with pictures

> **Approved by the owner on 2027-01-01 with every recommendation below, and built the same day** for 1.0 Beta 10.4.7. How it works
> now: [APP-STORE.md](../APP-STORE.md#on-the-player). Written at 1.0 Beta 10.4.6. The pictures are mockups at the player's
> 480 × 360 with real icons and screenshots; some of the apps in them are the SDK's examples, not apps of the store.

![The four pages](previews/app-store/overview.png)

## What is missing today

| Today | Why it matters |
| --- | --- |
| One list, A to Z | Updates and new apps stand anywhere in it |
| No search, no categories | Fine with 3 apps, not with 30. Six more are waiting in the issues |
| A coloured letter until an app is installed | The list the store signs names no icon |
| No screenshots on the player | They are in the store, but only the website shows them |
| The description is cut after two lines | Cartridge explains its buttons there; nobody can read it to the end |
| Update All is only under Manage | Get Apps is where people look for updates |

## The pages

**1. Get Apps.** A search field and a category button on top, the apps below.

- It opens on the first app. One step back is the category, one more the search, so nobody turns past them.
- Order: updates, then new apps (30 days), then the rest A to Z; what is installed comes last. It stays while the page is open.
- With an update there, the first row is **Update All**. It still leaves out an app that asks for more access.
- An app that needs a newer system says so in the list, not only on its page.

**2. Categories.** Select opens a small list with the number of apps in each. An empty category isn't shown, and the button only
appears once there are apps in two of them. **Updates** is in the list while there are any.

**3. Search.** Select on the field brings up the keyboard of the music search: results while typing, the wheel goes into them, and
the keys fold away. It looks at name, maker, category and description, and needs no Wi-Fi once the list is there. Nothing
found says so and offers all apps.

**4. An app's page.** Icon, maker, category, two lines of description, its pictures, and then Install, Update or Open.
**See Its Screens** shows the pictures on the whole screen, as skins do. **More About This App** has the full description, size, date,
licence and what it may use. What an app may use also stays on the first page, before Install.

## Categories

**Games · Music & Sync · News & Books · Tools.** One for each app. Of the three apps today and the six waiting, eight are games and
one is Music & Sync, so at first the category helps little; it is for what comes.

The maker chooses it in the form, and the maintainer can change it. It is kept in `listing.json`, not in the app's manifest: the
SDK and the platform stay as they are, and no maker has to send an app again.

## Left out

- **Ratings, comments, download numbers:** they need a server and accounts, and the feature baseline rules them out.
- **A row of category buttons** instead of one button: with one wheel, each would be a step on the way to the search.
- **Previous and Next to change the category:** they skip songs everywhere, also in menus.
- **A big "featured" picture:** somebody would have to keep it fresh, and it takes the room of two apps.

## How it would be built

| Step | What | Mainly touches |
| --- | --- | --- |
| 1 | The signed list names a category, an icon, and a checksum for each picture | `tools/apps`, the form, `reborn-store/src/apps.rs` |
| 2 | Get Apps: top bar, categories, order, Update All, real icons | `apps_page.rs`, `views_apps.rs`, `runtime/app_store.rs` |
| 3 | Search | `keyboard.rs`, `search_flow.rs` |
| 4 | The app's page with pictures | `views_apps.rs`, the picture code of `views_store.rs` |
| 5 | The website: the same search and categories | `site/apps`, from the skins page |

- **Shared, not copied:** the music search's keyboard and the skin store's pictures are written for one page each. Both are
  made general first, and both stores use the same code for fetching, checking and keeping pictures.
- **Older players** ignore the new parts of the list, and newer ones show an app without them as today. Step 1 can go online alone.
- **Restore Previous System:** the pages stay sub-pages with a filter; no new `Screen`.
- **Data:** an icon is 1 to 4 KB, a screenshot about 16 KB. Icons load for the rows on screen, screenshots when a page opens, and both are kept.
- **Skins:** the pages keep the drawer's look in every skin's colours.
- **To try on a player:** the wheel between list, category and search; typing with the buttons; slow Wi-Fi; no Wi-Fi.

## The owner's answers

Yes to each recommendation.

1. **One category button, or a row of them?** *Recommended: one button.*
2. **These four categories?** *Recommended: yes; a new one is easy to add later.*
3. **Open on the first app, or on the search field?** *Recommended: the first app.*
4. **The website in the same release?** *Recommended: yes.*
