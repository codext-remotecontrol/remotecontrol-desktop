package de.codext.remotecontrol.engine

import org.json.JSONArray
import org.json.JSONObject

internal fun JSONObject.toMap(): Map<String, Any?> = keys().asSequence().associateWith { plain(get(it)) }

private fun plain(v: Any?): Any? = when (v) {
  is JSONObject -> v.toMap()
  is JSONArray -> List(v.length()) { plain(v.get(it)) }
  JSONObject.NULL -> null
  // Sizes and times don't fit into an Int; to JavaScript all of them are numbers.
  is Long -> v.toDouble()
  else -> v
}
