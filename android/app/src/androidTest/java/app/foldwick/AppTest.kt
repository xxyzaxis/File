package app.foldwick

import android.os.Environment
import android.os.ParcelFileDescriptor
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class AppTest {

	@get:Rule
	val Screen = createEmptyComposeRule()

	private val Base = File(Environment.getExternalStorageDirectory(), "FoldwickTest")

	private fun shell(Command: String) {
		val Output = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(Command)
		ParcelFileDescriptor.AutoCloseInputStream(Output).use { it.readBytes() }
	}

	private fun await(Text: String) = Screen.waitUntilAtLeastOneExists(hasText(Text), 15000)

	@Before
	fun prepare() {

		shell("appops set app.foldwick MANAGE_EXTERNAL_STORAGE allow")
		Base.deleteRecursively()
		assertTrue(File(Base, "docs/deep").mkdirs())
		File(Base, "docs/deep/note.txt").writeText("hello")
		File(Base, "file 2.txt").writeText("two")
		File(Base, "file 10.txt").writeText("ten")

	}

	@Test
	fun archivesGoThereAndBack() {
		for ((Kind, Name) in listOf(0 to "a.zip", 1 to "a.7z", 2 to "a.tar.zst")) {

			val Password = if (Kind == 2) "" else "secret"
			val Made = Engine.compress(arrayOf(File(Base, "docs").path), File(Base, Name).path, Kind, Password)

			assertTrue("$Name: $Made", File(Made).isFile)
			assertTrue(Engine.list(Made, Password).any { it.endsWith("docs/deep/note.txt") })
			if (Kind != 2) assertEquals("!wrong", Engine.extract(Made, File(Base, "no").path, "bad", emptyArray()))

			val Out = File(Engine.extract(Made, File(Base, "out$Kind").path, Password, emptyArray()))
			assertEquals("hello", Out.walkTopDown().first { it.name == "note.txt" }.readText())

		}
	}

	@Test
	fun filesMoveCopyAndKeepTheirNames() {

		val Note = File(Base, "file 2.txt")
		val Copy = FileActions.transfer(listOf(Note), Base, false, {}) { false }.single()

		assertEquals("file 2 (2).txt", Copy.name)
		assertEquals("two", Copy.readText())

		val Moved = FileActions.transfer(listOf(Copy), File(Base, "docs"), true, {}) { false }.single()

		assertFalse(Copy.exists())
		assertEquals("two", Moved.readText())
		assertTrue(runCatching { FileActions.transfer(listOf(File(Base, "docs")), File(Base, "docs/deep"), false, {}) { false } }.isFailure)
		assertTrue(FileActions.compareNames("file 2", "file 10") < 0)
		assertTrue(FileActions.compareNames("File 010", "file 10") == 0)

	}

	@Test
	fun theScreensWork() {
		ActivityScenario.launch(MainActivity::class.java).use {

			await("Phone storage")
			Screen.onNodeWithText("Phone storage").performClick()
			await("FoldwickTest")
			shell("screencap -p /sdcard/foldwick-storage.png")
			Screen.onNodeWithText("FoldwickTest").performClick()
			await("file 10.txt")
			Screen.onNodeWithText("docs").performTouchInput { longClick() }
			Screen.onNodeWithContentDescription("Copy").performClick()
			await(" Paste here")
			shell("screencap -p /sdcard/foldwick-folder.png")
			Screen.onNodeWithText(" Paste here", useUnmergedTree = true).performClick()
			await("docs (2)")
			assertTrue(File(Base, "docs (2)/deep/note.txt").isFile)

		}
	}

}
