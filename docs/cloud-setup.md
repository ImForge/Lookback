# Turning on Google Drive and OneDrive

Google and Microsoft only let programs in that they know. Someone has to register Lookback with each of them once, and put the ids they give into the build. People who download Lookback do not need any of this.

The two are independent: Lookback works with only one of them. The names of buttons were checked in December 2026 and may change.

## Google Drive

Costs nothing.

1. Open the [Google Cloud console](https://console.cloud.google.com/) and create a project with the name `Lookback`.
2. Open [the Google Drive API](https://console.cloud.google.com/apis/library/drive.googleapis.com) and click **Enable**. Check at the top that the project `Lookback` is chosen.
3. Open [Google Auth Platform](https://console.cloud.google.com/auth/overview) and click **Get started**. Use `Lookback` as the app name, your email address for support and contact, and **External** as the audience.
4. Open **Data Access**, click **Add or remove scopes**, and add only `https://www.googleapis.com/auth/drive.file`. It should show up under "non-sensitive scopes". This is the permission that only covers files Lookback made itself.
5. Open **Clients**, click **Create client**, and choose **Desktop app**. The box that opens shows a **client ID** and a **client secret**. **Copy both now: Google shows the secret only this once.** If you miss it, add a new secret to the client.
6. Open **Audience** and click **Publish app**. While the app is in "Testing", only people on your list can sign in, and they have to do it again every 7 days.

Do not add a logo. Google then wants to verify the name and logo first, for which you need a website on a domain of your own.

Google calls it a "secret", but it cannot be one in a program that people download, and [Google's page for desktop apps](https://developers.google.com/identity/protocols/oauth2/native-app) says so too. What protects people is that each sign-in uses a new random secret that never leaves their PC.

## OneDrive

This needs an Azure account. It is free, but Microsoft may ask for a payment card to check who you are.

1. Create an [Azure account](https://azure.microsoft.com/pricing/purchase-options/azure-account) if you have none.
2. Open the [Microsoft Entra admin center](https://entra.microsoft.com), then **Entra ID**, **App registrations** and **New registration**.
3. Use `Lookback` as the name. People see it, and it becomes the name of the folder. As supported account types, choose **Personal accounts only**. Click **Register**.
4. Copy the **Application (client) ID** from the overview page. There is no secret.
5. Open **Authentication**, add the platform **Mobile and desktop applications**, and enter exactly `http://localhost` as the redirect URI. Under the advanced settings, set **Allow public client flows** to **Yes**, and save.
6. Open **API permissions**, **Add a permission**, **Microsoft Graph**, **Delegated permissions**, and add `Files.ReadWrite.AppFolder`.

## Putting the ids into the build

On GitHub, open **Settings**, **Secrets and variables**, **Actions**, and the tab **Variables**. Add those that you have:

| Name | Value |
| --- | --- |
| `LOOKBACK_GOOGLE_ID` | Google's client ID |
| `LOOKBACK_GOOGLE_SECRET` | Google's client secret |
| `LOOKBACK_MICROSOFT_ID` | Microsoft's application (client) ID |

The next build has them. For a build on your own PC, set environment variables with the same names first:

```powershell
$env:LOOKBACK_GOOGLE_ID = "..."
$env:LOOKBACK_GOOGLE_SECRET = "..."
cargo run --release -p lookback -- --config D:\test\config.toml
```

Pull requests from forks are built without them.
