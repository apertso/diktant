package app.diktant

internal fun checkDelivery() {
    val target = DictationTarget()
    val first = mutableListOf<String>()
    val second = mutableListOf<String>()
    var editor: MutableList<String>? = first
    fun begin() = target.begin(editor != null)
    fun send() = target.finish("One.", editor != null) { editor!!.add(it) }
    check(!target.begin(false))
    check(begin() && !begin())
    editor = null
    check(!begin())
    editor = second
    check(send() == null && send() != null)
    check(begin())
    editor = null
    check(send() == "No writable text field in focus")
    editor = first
    check(send() != null)
    check(begin())
    target.cancel()
    check(send() != null)
    check(begin() && target.finish("One.", true, null) != null)
    check(begin() && target.finish("One.", true) { error("Connection failed") } != null)
    check(send() != null)
    check(first.isEmpty() && second == listOf("One."))
}
