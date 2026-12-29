# The Android App

## The App

`android/` is a native app for Android 8 and later: mail, calendar, tasks, the wiki and people, with swipes, an offline copy and light and dark.

**Install it with updates:** in [Obtainium](https://github.com/ImranR98/Obtainium), add the app `https://github.com/tiavision/caley` and filter its APKs (a regular expression) by `caley-app`. It installs the newest [release](https://github.com/tiavision/caley/releases) and offers the later ones. By hand: `caley-app-<version>.apk` of the release.

**Test builds:** every push that changes `android/` builds an APK (Actions → App, the artifact `caley-app`). To build it yourself: a JDK (17 or later) and the Android SDK, then `./gradlew :app:assembleDebug` in `android/`.

## The Signing Key

Android installs an update only when it is signed with the same key as the app on the phone, so the repository needs a key that never changes. Without one, releases carry no `caley-app` APK, and test builds are signed with a stand-in key that changes now and then.

1. **Make the key** on your own computer (`keytool` comes with Java). It asks for a password; one without backslashes:

   ```bash
   keytool -genkeypair -keystore caley.jks -alias caley -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Caley"
   ```

2. **Back it up**: `caley.jks` and its password, somewhere safe and outside the repository. Once it is lost, the app on the phones can never be updated again, only uninstalled and installed anew.
3. **Give it to GitHub** as secrets of the repository (Settings → Secrets and variables → Actions): `ANDROID_KEYSTORE` (what `base64 -w0 caley.jks` prints), `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` (`caley`).

An app installed before, signed with the stand-in key or under the earlier ID `app.caley.android`, has to be uninstalled first: two of them would both answer the sign-in. What was only on the phone goes with it (mails not sent, changes not synced, the phone's access to the vault); the rest is on the server.

## Google Play

With the signing key in place, every run of the App workflow (Actions → App) also has the bundle Google Play takes: the artifact `caley-play-bundle`, an `.aab` file in a zip. Nothing is uploaded by itself.

Play signs what it gives to phones, so it must have the same key: only then can the app from Play and the one from GitHub update each other. That is set while the app's first release is made, before anyone installs it: App signing → **Change app signing key** → the option to export and upload a key from a Java keystore. Play Console then gives a tool (PEPK) and the command to run beside `caley.jks`; the file it makes is encrypted for Google. The same key goes on signing the uploads.

Each upload needs a higher version code than the last; it is the number of commits, so a bundle of a later commit on main has one.

## Phone App Sign-In

The Android app (`android/`) signs in once, in the phone's browser. Where Caley is reachable by itself there is nothing to set up: install the app ([above](#the-app)), enter Caley's address and sign in as on the web. Caley then asks whether to let the app in.

The provider needs no other client for this. Caley gives the phone a sign-in of its own, which ends when you sign out in the app or under Settings → Phones signed in, or when the phone was not used for 90 days. Removing or disabling someone at the provider does not end it by itself. Where the server is in the phone's own network, Android 17 and later ask whether the app may reach devices nearby; without that it cannot reach the server there. The app needs an `https://` address: behind a TLS proxy, set `APP_BASE_URL` to it (or `TRUSTED_PROXIES`).

## Behind a Proxy With a Sign-In of Its Own

A proxy that asks for a sign-in before anything reaches Caley (forward auth) stops the app. With [authward](https://github.com/tiaforge/authward) the app can sign in at the identity provider instead, and that one sign-in opens the proxy and Caley. Only this setup needs the steps below.

The app needs a client of its own at the provider. Keep the client the web pages sign in with (`OIDC_CLIENT_ID`) as it is. The steps below use Pocket ID's words; another provider needs the same things.

1. **Make an API for Caley** at the provider, e.g. `https://calendar.example.com/api`, with a permission, e.g. `caley`. The address is only a name and need not open anything, but it must be written exactly the same in every step.
2. **Make a second client** for the app, e.g. `Caley app`:
   - callback URL `app.caley://signed-in`
   - public client (no secret), with PKCE
   - open to the people who use the app, if clients are limited to groups
3. **Connect the two:** in the API, under its Clients, allow `Caley app` the permission `caley` on behalf of people.
4. **Tell Caley** and restart it:

   ```bash
   APP_CLIENT_ID=<the client ID of "Caley app", not OIDC_CLIENT_ID>
   APP_RESOURCE=https://calendar.example.com/api
   APP_SCOPES=caley   # the API's permission; leave it out if there is none
   ```

5. **Tell authward**, if it is in front of Caley, on Caley's host, and restart it:

   ```toml
   [host."calendar.example.com"]
   resource = "https://calendar.example.com/api"
   bypass_paths = ["/api/auth/app"]
   ```

   The open path is where the app learns how to sign in. It says only the provider's address, the client ID, the resource and the scopes, none of which is secret.
6. **Check it:** `https://calendar.example.com/api/auth/app`, opened in a private browser window, shows `"enabled":true` and your client ID. A sign-in page instead means that step 5 is missing; `"enabled":false` that step 4 is.
7. **Install the app** ([above](#the-app)), enter Caley's address and sign in.

If Caley's host in authward has a `required_group`, the app's token must name the person's groups too. Pocket ID (3.0 or later) leaves them out of access tokens unless told otherwise:

1. Turn on the feature Claim mappings, duplicate the built-in policy, and in the copy edit the claim `groups`: under "Included in", also tick the access token.
2. Choose that policy in the settings of `Caley app` (Claim mapping policy). Other clients keep theirs.
3. Have the app ask for the groups: `APP_SCOPES="caley groups"`.

Then sign in to the app again: a token from before does not have them.

For other setups: the app sends its token in the header `X-Auth-Token` (authward's default), and a proxy with a sign-in of its own must accept such tokens or let the app's requests through. The provider must sign the token as a JWT whose audience is the resource and which names the client (`client_id` or `azp`). Whose data the app reaches follows `OIDC_USER_ID_CLAIM`, as in the browser.
