package com.nexorahost.nexoravault

import android.Manifest
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.CalendarContract
import android.provider.CalendarContract.Calendars
import android.provider.CalendarContract.Events
import android.provider.CalendarContract.Reminders
import org.json.JSONArray
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneOffset

/**
 * Fristen im Handy-Kalender: eigener, nur lokaler Kalender „NexoraVault“ (kein Konto, keine Cloud).
 * Ausschalten löscht den ganzen Kalender wieder. Was eingetragen wird, bestimmen die Filter
 * (Arten, Bereiche, Erinnerung), gespeichert in den App-Einstellungen.
 */
class CalendarSync(private val ctx: Context) {
    private val prefs = ctx.getSharedPreferences("nexoravault", Context.MODE_PRIVATE)

    companion object {
        const val ACCOUNT = "NexoraVault"
        val PERMISSIONS = arrayOf(Manifest.permission.READ_CALENDAR, Manifest.permission.WRITE_CALENDAR)

        /** Arten wie in der Weboberfläche; „contract“ = Kündigungsfristen aus Verträgen. */
        val KINDS = listOf("contract", "payment", "warranty", "renewal", "tax", "other")

        /** Erinnerung als Minuten vor Beginn des ganztägigen Termins: am Erinnerungstag um 9 Uhr. */
        fun reminderMinutes(days: Int): Int = if (days <= 0) 0 else days * 1440 - 9 * 60

        /** Termin gehört in den Kalender? (rein, ohne Android – testbar) */
        fun wanted(d: JSONObject, kinds: Set<String>, spaces: Set<String>): Boolean {
            if (!d.optBoolean("in_calendar", true) || !d.isNull("done_at")) return false
            val kind = if (!d.isNull("contract_id")) "contract" else d.optString("kind", "other")
            if (kind !in kinds) return false
            return spaces.isEmpty() || d.optString("space_id") in spaces
        }
    }

    fun hasPermission() = PERMISSIONS.all { ctx.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    var enabled: Boolean
        get() = prefs.getBoolean("cal_on", false)
        set(v) = prefs.edit().putBoolean("cal_on", v).apply()

    /** Filter als JSON: {"kinds":[…], "spaces":[…] (leer = alle), "remind": -1 (wie in NexoraVault) oder Tage} */
    var settings: JSONObject
        get() = runCatching { JSONObject(prefs.getString("cal_settings", null) ?: "") }.getOrElse {
            JSONObject().put("kinds", JSONArray(KINDS)).put("spaces", JSONArray()).put("remind", -1)
        }
        set(v) = prefs.edit().putString("cal_settings", v.toString()).apply()

    fun status(): String = JSONObject()
        .put("enabled", enabled)
        .put("permission", hasPermission())
        .put("settings", settings)
        .put("last", prefs.getString("cal_last", ""))
        .toString()

    private fun asSync(uri: Uri): Uri = uri.buildUpon()
        .appendQueryParameter(CalendarContract.CALLER_IS_SYNCADAPTER, "true")
        .appendQueryParameter(Calendars.ACCOUNT_NAME, ACCOUNT)
        .appendQueryParameter(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
        .build()

    private fun calendarId(create: Boolean): Long? {
        ctx.contentResolver.query(
            Calendars.CONTENT_URI, arrayOf(Calendars._ID),
            "${Calendars.ACCOUNT_NAME} = ? AND ${Calendars.ACCOUNT_TYPE} = ?",
            arrayOf(ACCOUNT, CalendarContract.ACCOUNT_TYPE_LOCAL), null,
        )?.use { if (it.moveToFirst()) return it.getLong(0) }
        if (!create) return null
        val v = ContentValues().apply {
            put(Calendars.ACCOUNT_NAME, ACCOUNT)
            put(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
            put(Calendars.NAME, "nexoravault")
            put(Calendars.CALENDAR_DISPLAY_NAME, "NexoraVault – Fristen")
            put(Calendars.CALENDAR_COLOR, 0xFF7C3AED.toInt())
            put(Calendars.CALENDAR_ACCESS_LEVEL, Calendars.CAL_ACCESS_READ)
            put(Calendars.OWNER_ACCOUNT, ACCOUNT)
            put(Calendars.VISIBLE, 1)
            put(Calendars.SYNC_EVENTS, 1)
            put(Calendars.CALENDAR_TIME_ZONE, "UTC")
        }
        return ctx.contentResolver.insert(asSync(Calendars.CONTENT_URI), v)?.let { ContentUris.parseId(it) }
    }

    /** Kalender samt aller Termine entfernen. */
    fun removeAll() {
        if (!hasPermission()) return
        calendarId(false)?.let { ctx.contentResolver.delete(asSync(ContentUris.withAppendedId(Calendars.CONTENT_URI, it)), null, null) }
        prefs.edit().remove("cal_last").apply()
    }

    /**
     * Fristen (JSON-Liste aus /api/deadlines) abgleichen: neue eintragen, geänderte anpassen,
     * erledigte/gelöschte/herausgefilterte entfernen. Liefert die Zahl der Termine im Kalender.
     */
    fun sync(deadlinesJson: String, serverUrl: String): Int {
        if (!enabled || !hasPermission()) return -1
        val cal = calendarId(true) ?: return -1
        val s = settings
        val kinds = s.optJSONArray("kinds")?.let { a -> (0 until a.length()).map { a.getString(it) }.toSet() } ?: KINDS.toSet()
        val spaces = s.optJSONArray("spaces")?.let { a -> (0 until a.length()).map { a.getString(it) }.toSet() } ?: emptySet()
        val remind = s.optInt("remind", -1)
        val list = JSONArray(deadlinesJson)

        // Vorhandene Termine: Frist-ID → (Termin-ID, Fingerabdruck)
        val existing = HashMap<String, Pair<Long, String>>()
        ctx.contentResolver.query(
            asSync(Events.CONTENT_URI), arrayOf(Events._ID, Events._SYNC_ID, Events.SYNC_DATA1),
            "${Events.CALENDAR_ID} = ?", arrayOf(cal.toString()), null,
        )?.use { c -> while (c.moveToNext()) c.getString(1)?.let { existing[it] = c.getLong(0) to (c.getString(2) ?: "") } }

        val keep = HashSet<String>()
        for (i in 0 until list.length()) {
            val d = list.getJSONObject(i)
            if (!wanted(d, kinds, spaces)) continue
            val day = runCatching { LocalDate.parse(d.getString("due_date")) }.getOrNull() ?: continue
            val id = d.getString("id")
            val days = if (remind >= 0) remind else d.optInt("remind_days", 7)
            val title = d.optString("title")
            val notes = d.optString("notes")
            val desc = buildString {
                if (notes.isNotBlank()) append(notes.trim()).append("\n\n")
                append("NexoraVault: ").append(serverUrl.trimEnd('/')).append("/deadlines")
            }
            val print = listOf(day, title, desc, days).joinToString("|")
            keep += id
            val old = existing[id]
            if (old != null && old.second == print) continue
            val start = day.atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()
            val v = ContentValues().apply {
                put(Events.CALENDAR_ID, cal)
                put(Events.TITLE, title)
                put(Events.DESCRIPTION, desc)
                put(Events.ALL_DAY, 1)
                put(Events.DTSTART, start)
                put(Events.DTEND, start + 86_400_000L)
                put(Events.EVENT_TIMEZONE, "UTC")
                put(Events.AVAILABILITY, Events.AVAILABILITY_FREE)
                put(Events.HAS_ALARM, 1)
                put(Events._SYNC_ID, id)
                put(Events.SYNC_DATA1, print)
            }
            val eventId = if (old != null) {
                ctx.contentResolver.update(asSync(ContentUris.withAppendedId(Events.CONTENT_URI, old.first)), v, null, null)
                ctx.contentResolver.delete(asSync(Reminders.CONTENT_URI), "${Reminders.EVENT_ID} = ?", arrayOf(old.first.toString()))
                old.first
            } else {
                ctx.contentResolver.insert(asSync(Events.CONTENT_URI), v)?.let { ContentUris.parseId(it) } ?: continue
            }
            ctx.contentResolver.insert(asSync(Reminders.CONTENT_URI), ContentValues().apply {
                put(Reminders.EVENT_ID, eventId)
                put(Reminders.MINUTES, reminderMinutes(days))
                put(Reminders.METHOD, Reminders.METHOD_ALERT)
            })
        }
        for ((id, ev) in existing) {
            if (id !in keep) ctx.contentResolver.delete(asSync(ContentUris.withAppendedId(Events.CONTENT_URI, ev.first)), null, null)
        }
        prefs.edit().putString("cal_last", java.time.Instant.now().toString()).apply()
        return keep.size
    }
}
