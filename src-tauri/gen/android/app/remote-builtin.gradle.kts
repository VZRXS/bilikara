// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import com.android.build.api.dsl.ApplicationExtension

// The App's bundled Remote page (RemoteModeActivity serves it under the scanned
// origin). Its file list is the public Remote sync list, so both stay identical:
// scripts/sync_internet_remote_assets.ps1 plus static/pic and the App-only
// classifier static/remote-builtin.js.
val remoteBuiltinAssets = layout.buildDirectory.dir("generated/remote-builtin-assets")
val remoteRepository = file("../../../../")
val remoteSyncScript = remoteRepository.resolve("scripts/sync_internet_remote_assets.ps1")
val remoteStaticRoot = remoteRepository.resolve("static")
// The same rule as RemoteBuiltin.safeName: plain relative names, one optional directory.
val remoteAssetName = Regex("""[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*(?:/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)?""")

fun remoteSyncList(): List<String> {
    // Read the `$files = @( ... )` block line by line; comments never end it.
    val names = mutableListOf<String>()
    var inside = false
    for (raw in remoteSyncScript.readLines()) {
        val line = raw.substringBefore('#').trim()
        if (!inside) {
            if (Regex("""^\${'$'}files\s*=\s*@\($""").matches(line)) inside = true
            continue
        }
        if (line == ")") return names
        Regex("^\"([^\"]+)\",?$").matchEntire(line)?.let { names += it.groupValues[1] }
            ?: check(line.isEmpty()) { "Unexpected line in the Remote sync list: $raw" }
    }
    error("Remote sync list not found in ${remoteSyncScript.name}")
}

val prepareRemoteBuiltin = tasks.register("prepareBilikaraRemoteBuiltin") {
    val listed = remoteSyncList()
    inputs.file(remoteSyncScript)
    inputs.files(listed.map { remoteStaticRoot.resolve(it) } + remoteStaticRoot.resolve("remote-builtin.js"))
    inputs.dir(remoteStaticRoot.resolve("pic"))
    outputs.dir(remoteBuiltinAssets)
    doLast {
        check(listed.isNotEmpty() && "remote.html" in listed) { "Remote sync list is empty or lacks remote.html" }
        val pictures = remoteStaticRoot.resolve("pic").listFiles { entry -> entry.isFile }.orEmpty()
            .map { "pic/${it.name}" }.sorted()
        val names = (listed + "remote-builtin.js" + pictures).distinct()
        names.forEach { check(remoteAssetName.matches(it) && !it.startsWith(".")) { "Unsafe bundled Remote asset name: $it" } }
        val target = remoteBuiltinAssets.get().dir("remote-builtin").asFile
        target.deleteRecursively()
        for (name in names) {
            val source = remoteStaticRoot.resolve(name)
            check(source.isFile) { "Bundled Remote asset missing: $name" }
            val output = target.resolve(name).also { it.parentFile.mkdirs() }
            // Text is stored with LF so every checkout builds the same bytes.
            val text = Regex("""\.(html|js|css|json|md)$|LICENSE$""").containsMatchIn(name)
            if (text) output.writeText(source.readText(Charsets.UTF_8).replace("\r\n", "\n"), Charsets.UTF_8)
            else source.copyTo(output, overwrite = true)
        }
        target.resolve("manifest.txt").writeText(names.joinToString("\n", postfix = "\n"))
    }
}
extensions.configure<ApplicationExtension> {
    sourceSets.getByName("main").assets.srcDir(remoteBuiltinAssets)
}
// Lint reads the assets too, but only in a release build.
tasks.matching {
    it.name.startsWith("merge") && it.name.endsWith("Assets") || it.name.contains("lint", ignoreCase = true)
}.configureEach {
    dependsOn(prepareRemoteBuiltin)
}
