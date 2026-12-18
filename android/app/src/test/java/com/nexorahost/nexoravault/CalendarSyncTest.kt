package com.nexorahost.nexoravault

import org.junit.Assert.assertEquals
import org.junit.Test

class CalendarSyncTest {
    @Test
    fun reminderAtNineOnReminderDay() {
        // Ganztägiger Termin beginnt um 0 Uhr: 7 Tage vorher um 9 Uhr = 7*24h − 9h
        assertEquals(7 * 1440 - 540, CalendarSync.reminderMinutes(7))
        assertEquals(1440 - 540, CalendarSync.reminderMinutes(1))
        assertEquals(0, CalendarSync.reminderMinutes(0))
    }
}
