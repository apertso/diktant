package app.diktant

internal fun checkPunctuation() {
    for ((draft, candidate) in listOf(
        "I left the map? On the kitchen table." to "I left the map on the kitchen table.",
        "Мы вернулись? До заката." to "Мы вернулись до заката.",
        "Where did you park." to "Where did you park?",
        "Сколько стоит билет." to "Сколько стоит билет?",
        "The oven is on?" to "The oven is on?",
        "Обед готов." to "Обед готов."
    )) check(Editing.checked(draft, candidate) == candidate) { draft }
    check(Editing.checked("I ordered 3? Red pens.", "I ordered 4 red pens.") == null)
    check(Editing.checked("Куда едет поезд? Я хочу знать.", "Поезд.") == null)
}
