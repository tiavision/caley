# The Android App

## The App

`android/` is a native app for Android 8 and later: mail, calendar, tasks, the wiki and people, with swipes, an offline copy and light and dark.

**Install it with updates:** in [Obtainium](https://github.com/ImranR98/Obtainium), add the app `https://github.com/tiavision/caley` and filter its APKs (a regular expression) by `caley-app`. It installs the newest [release](https://github.com/tiavision/caley/releases) and offers the later ones. By hand: `caley-app-<version>.apk` of the release.

**Google Play:** a test is being prepared, and [testers are welcome](android-test.md).

[Privacy policy](privacy.md) · [Delete your account](delete-account.md)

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

With the signing key in place, every run of the App workflow (Actions → App) also has the bundle Google Play takes: the artifact `caley-play-bundle`, an `.aab` file in a zip.

Play signs what it gives to phones, so it must have the same key: only then can the app from Play and the one from GitHub update each other. That is set while the app's first release is made, before anyone installs it: App signing → **Change app signing key** → the option to export and upload a key from a Java keystore. Play Console then gives a tool (PEPK) and the command to run beside `caley.jks`; the file it makes is encrypted for Google. The same key goes on signing the uploads.

Each upload needs a higher version code than the last; it is the minutes since the beginning of 2026, so a later build always has one.

### New Versions by Themselves

Once set up, each Caley release also puts the app into Google Play's **internal test**, and never further: a closed or open test and the public release stay yours to make in the Play Console. Without the setup a release leaves Google Play out. No key or password is stored anywhere: Google trusts this repository's Release workflow on `main` and gives it access for an hour.

1. **Make the access at Google.** Open [Cloud Shell](https://shell.cloud.google.com/) with the Google account you like (it needs no billing) and paste this. It makes a project of its own, in which the service account has no rights at all. It takes some minutes, since Google does not take a new project's rights at once, and can be run again: it goes on where it stopped.

   ```bash
   cat > play.sh <<'END'
   set -eu
   # the project of an earlier run, else a new one
   project="$(gcloud projects list --filter='projectId:caley-play-* AND lifecycleState:ACTIVE' --format='value(projectId)' --limit=1)"
   if [ -z "$project" ]; then
     project="caley-play-$(openssl rand -hex 3)"
     gcloud projects create "$project" --name="Caley Play"
   fi
   me="$(gcloud config get-value account 2>/dev/null)"
   number="$(gcloud projects describe "$project" --format='value(projectNumber)')"
   account="caley-release@$project.iam.gserviceaccount.com"
   here=(--location=global --project="$project")
   echo "Project $project. Roles of $me in it:" $(gcloud projects get-iam-policy "$project" --flatten=bindings --filter="bindings.members:user:$me" --format='value(bindings.role)')

   # Google needs some minutes until a new project's rights and services count everywhere: asks again until then
   again() {
     local answer n
     for n in $(seq 24); do
       if answer="$("$@" 2>&1)" || [[ "$answer" == *ALREADY_EXISTS* ]]; then return 0; fi
       if [[ "$answer" != *PERMISSION_DENIED* && "$answer" != *NOT_FOUND* && "$answer" != *"does not exist"* ]]; then break; fi
       if [ "$n" = 8 ] && [[ "$answer" == *workloadIdentityPool* ]]; then
         echo "Still refused: giving $me the role for it"
         gcloud projects add-iam-policy-binding "$project" --member="user:$me" --role=roles/iam.workloadIdentityPoolAdmin --condition=None > /dev/null || break
       fi
       echo "Not ready yet, asking again in 15 seconds ($n of 24)"
       sleep 15
     done
     echo "$answer"
     echo "This did not work. Run the block again later, or show the lines above."
     exit 1
   }

   again gcloud services enable androidpublisher.googleapis.com iamcredentials.googleapis.com iam.googleapis.com sts.googleapis.com --project="$project"
   gcloud iam service-accounts describe "$account" --project="$project" > /dev/null 2>&1 ||
     again gcloud iam service-accounts create caley-release --display-name="Caley releases" --project="$project"
   gcloud iam workload-identity-pools describe github "${here[@]}" > /dev/null 2>&1 ||
     again gcloud iam workload-identity-pools create github "${here[@]}"
   gcloud iam workload-identity-pools providers describe caley --workload-identity-pool=github "${here[@]}" > /dev/null 2>&1 ||
     again gcloud iam workload-identity-pools providers create-oidc caley --workload-identity-pool=github "${here[@]}" \
       --issuer-uri=https://token.actions.githubusercontent.com \
       --attribute-mapping="google.subject=assertion.sub,attribute.repository_id=assertion.repository_id" \
       --attribute-condition="assertion.repository_id == '1471476419' && assertion.workflow_ref in ['tiavision/caley/.github/workflows/release.yml@refs/heads/main', 'tiavision/caley/.github/workflows/play.yml@refs/heads/main']"
   again gcloud iam service-accounts add-iam-policy-binding "$account" --project="$project" --role=roles/iam.workloadIdentityUser --condition=None \
     --member="principalSet://iam.googleapis.com/projects/$number/locations/global/workloadIdentityPools/github/attribute.repository_id/1471476419"
   echo
   echo "Done:"
   echo "PLAY_SERVICE_ACCOUNT    $account"
   echo "PLAY_IDENTITY_PROVIDER  projects/$number/locations/global/workloadIdentityPools/github/providers/caley"
   END
   bash play.sh
   ```

2. **Let it into the Play Console:** Users and permissions → invite a new user, with the `PLAY_SERVICE_ACCOUNT` address the script printed. Nothing under account permissions; under app permissions add Caley with **Release apps to testing tracks** alone (the Play Console may tick read-only ones with it). Google has no smaller right than all testing tracks; that only the internal one is used is up to `.github/scripts/play-internal.sh`.
3. **Tell GitHub:** the repository's Settings → Secrets and variables → Actions → **Variables** → New repository variable, twice, with the names and values the script printed. Neither is a secret.
4. **Check it** after some minutes: Actions → Google Play → Run workflow, on `main`. This changes nothing and says whether the access works.

While the app's setup in the Play Console is not finished, Google may take only drafts from outside. The release then waits under Internal testing, the workflow says so, and you roll it out there with a tap.

To end the access, remove the user in the Play Console, or delete the project.

### The Page in the Store

`LiveScreensTest`'s `store_pictures` takes the pictures of the store page (1080 by 1920, English and German) from a demo server: `CALEY_TEST_URL=http://localhost:3000 ./gradlew :app:testDebugUnitTest --tests '*store_pictures*'`, then `app/build/screens/store-*`. The privacy policy and the page about deleting an account that Google Play asks for are [privacy.md](privacy.md) and [delete-account.md](delete-account.md): what they and the data safety form say must stay true when the app changes.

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
