package app.diktant

internal fun checkDelivery() {
    val field = InputField("editor", 4, "body", 1, 2, 2)
    val target = DictationTarget()
    val inserted = mutableListOf<String>()
    fun send(current: InputField?) = target.finish("One.", current) { inserted.add(it) }
    target.focus(field)
    check(!target.begin(null))
    check(target.begin(field))
    check(target.focus(field.copy(), restarting = true))
    check(send(field) == null)
    check(send(field) != null)
    for (other in listOf(null, field.copy(app = "other"), field.copy(id = 5), field.copy(type = 2),
                         field.copy(name = "subject"), field.copy(start = 4, end = 4))) {
        check(target.begin(field))
        check(send(other) != null)
    }
    check(target.begin(field))
    target.focus(field.copy()) // Same IDs in a different input session.
    check(send(field) == "Text field changed")
    check(target.begin(field))
    target.cancel("Cursor moved")
    target.focus(field, restarting = true)
    check(send(field) == "Cursor moved")
    check(target.begin(field))
    target.focus(null)
    target.focus(field, restarting = true)
    check(send(field) != null)
    check(target.begin(field))
    check(target.finish("One.", field, null) != null)
    check(target.begin(field))
    check(target.finish("One.", field) { error("Connection failed") } != null)
    check(send(field) != null)
    check(inserted == listOf("One."))
}
