package com.guzhengsvt.chatanalyzer

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager

internal fun chatFilePickerIntents(packages: PackageManager): List<Intent> = buildList {
    val document = Intent(Intent.ACTION_OPEN_DOCUMENT)
        .addCategory(Intent.CATEGORY_OPENABLE)
        .setType("*/*")
    for (name in listOf("com.android.documentsui", "com.google.android.documentsui")) {
        val intent = Intent(document).setPackage(name)
        val activity = packages.resolveActivity(intent, PackageManager.MATCH_DEFAULT_ONLY)?.activityInfo
        val systemFlags = ApplicationInfo.FLAG_SYSTEM or ApplicationInfo.FLAG_UPDATED_SYSTEM_APP
        if (activity != null && activity.exported && activity.applicationInfo.flags and systemFlags != 0) {
            add(intent.setClassName(activity.packageName, activity.name))
        }
    }
    val mt = Intent(document).setAction(Intent.ACTION_GET_CONTENT).setPackage("bin.mt.plus")
    val mtActivity = packages.resolveActivity(mt, PackageManager.MATCH_DEFAULT_ONLY)?.activityInfo
    if (mtActivity != null && mtActivity.exported) {
        add(mt.setClassName(mtActivity.packageName, mtActivity.name))
    }
    add(document)
}
