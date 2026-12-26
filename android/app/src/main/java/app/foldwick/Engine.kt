package app.foldwick

object Engine {

	init {
		System.loadLibrary("fw_android")
	}

	@JvmStatic
	external fun list(Archive: String, Password: String): Array<String>

	@JvmStatic
	external fun extract(Archive: String, Into: String, Password: String, Only: Array<String>): String

	@JvmStatic
	external fun compress(Sources: Array<String>, Archive: String, Kind: Int, Password: String): String

	@JvmStatic
	external fun percent(): Int

	@JvmStatic
	external fun cancel()

}
