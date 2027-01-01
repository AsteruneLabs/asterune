package com.asterune.bridge.ui

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext

private val Light = lightColorScheme(
    primary = Color(0xFF5B4FD6),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE4DFFF),
    onPrimaryContainer = Color(0xFF16007A),
    secondary = Color(0xFF5E5C71),
    secondaryContainer = Color(0xFFE4E0F9),
    tertiary = Color(0xFF1F7A5C),
    tertiaryContainer = Color(0xFFA6F2CF),
    onTertiaryContainer = Color(0xFF002117),
    background = Color(0xFFFCF8FF),
    surface = Color(0xFFFCF8FF),
)

private val Dark = darkColorScheme(
    primary = Color(0xFFC6BFFF),
    onPrimary = Color(0xFF2A1A9C),
    primaryContainer = Color(0xFF4236BC),
    onPrimaryContainer = Color(0xFFE4DFFF),
    secondary = Color(0xFFC8C3DC),
    secondaryContainer = Color(0xFF474459),
    tertiary = Color(0xFF8AD6B4),
    tertiaryContainer = Color(0xFF005139),
    onTertiaryContainer = Color(0xFFA6F2CF),
    background = Color(0xFF13111F),
    surface = Color(0xFF13111F),
)

@Composable
fun BridgeTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    val scheme = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> Dark
        else -> Light
    }
    MaterialTheme(colorScheme = scheme, content = content)
}
