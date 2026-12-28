# Notifications for phones

Notifications in browsers and in the desktop app work without any setup. A phone that sleeps is different: only Apple or Google can wake it, and they take that only from whoever published the app.

So your server asks a **push relay**, a small program that holds the keys of the publisher. It gets no messages and no names, only that a certain phone should wake up. The phone then asks your server what there is.

> Without a relay, phones get notifications only while the app is open.

## Which way is yours

| Whose app your people use | What you need |
| --- | --- |
| One that somebody else has published | The address of their relay and a token for it, both from them |
| One that you have built and published yourself | Your own keys from Apple and Google, and the relay that comes with the server |

## With somebody else's relay

An owner can enter the address and the token in the settings of the server, under **Variables**. Or put them into `aulora/.env`, and run `auloractl install`:

```sh
PUSH_RELAY_URL=https://push.example.com
PUSH_RELAY_TOKEN=...
```

## With your own keys

Put the keys into `aulora/.env`. One of the two is enough, if you only have an app for one kind of phone:

| For | Settings |
| --- | --- |
| iPhone | `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_KEY_P8` and `APNS_TOPIC` |
| Android | `FCM_PROJECT_ID` and `FCM_SERVICE_ACCOUNT_JSON` |

Then start the relay:

```sh
auloractl push-relay on
```

Only your server can reach it. `auloractl push-relay off` removes it again, and your keys stay in the file.

## Try it

1. `auloractl check` says whether the server reaches the relay.
2. Sign in on a phone and allow notifications under **Account → Notifications**.
3. Lock the phone, and close Aulora everywhere else. While you use it on another device, the phone stays silent.
4. Let somebody write to you.

## Phones without Google

Some Android phones have no Google services and use UnifiedPush instead. The relay that comes with the server can't wake those.

## If it doesn't work

| What happens | What to do |
| --- | --- |
| No phone is woken | Run `auloractl check`, and look at what it says about the push relay |
| Only iPhones or only Android phones are woken | The keys for the other kind are missing or wrong |
| One person gets nothing | Let them go through [Notifications](notifications.md). Often the phone doesn't allow them, or it is a quiet time |
| The phone only says that there is something new | It was woken, but couldn't reach your server. Look whether the public address works from outside your network |
| Nothing comes after you have restored a backup | Run `auloractl go-live` |
