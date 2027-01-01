package com.asterune.bridge.ui

import android.os.Build
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DeveloperBoard
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.LinkOff
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PhoneAndroid
import androidx.compose.material.icons.rounded.PlayCircle
import androidx.compose.material.icons.rounded.ScreenshotMonitor
import androidx.compose.material.icons.rounded.SportsEsports
import androidx.compose.material.icons.rounded.Usb
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.AssistChipDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.asterune.bridge.BridgeUi
import com.asterune.bridge.DeviceIdentity
import com.asterune.bridge.R
import com.asterune.bridge.RunState
import com.asterune.bridge.StudioEntry

data class HomeActions(
    val connect: (StudioEntry) -> Unit,
    val connectTo: (String) -> Unit,
    val disconnect: () -> Unit,
    val forget: (String) -> Unit,
    val pair: (String) -> Unit,
    val cancelPairing: () -> Unit,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BridgeHome(ui: BridgeUi, actions: HomeActions) {
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior(rememberTopAppBarState())
    var typing by remember { mutableStateOf(false) }
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Image(
                            painterResource(R.drawable.ic_launcher_foreground),
                            contentDescription = null,
                            modifier = Modifier.size(40.dp),
                        )
                        Spacer(Modifier.width(4.dp))
                        Text("Asterune Bridge", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                },
                scrollBehavior = scroll,
            )
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(
                start = 16.dp,
                end = 16.dp,
                top = padding.calculateTopPadding() + 4.dp,
                bottom = padding.calculateBottomPadding() + 24.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item(key = "hero") { ConnectionHero(ui, actions) }
            ui.run?.let { run -> item(key = "run") { RunCard(run) } }
            val here = ui.studio?.address
            val nearby = ui.found.filter { it.address != here || ui.connection != "connected" }
            if (nearby.isNotEmpty()) {
                item(key = "nearby-title") { SectionTitle("Studios nearby") }
                item(key = "nearby") {
                    Group { nearby.forEach { studio -> StudioRow(studio, onClick = { actions.connect(studio) }) } }
                }
            }
            val paired = ui.paired.filter { it.id != ui.studio?.id || ui.connection != "connected" }
            if (paired.isNotEmpty()) {
                item(key = "paired-title") { SectionTitle("Paired") }
                item(key = "paired") {
                    Group {
                        paired.forEach { studio ->
                            StudioRow(
                                studio,
                                onClick = { actions.connect(studio) },
                                onForget = studio.id?.let { id -> { actions.forget(id) } },
                            )
                        }
                    }
                }
            }
            item(key = "address") {
                OutlinedButton(
                    onClick = { typing = true },
                    modifier = Modifier.fillMaxWidth().height(52.dp),
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null)
                    Spacer(Modifier.width(8.dp))
                    Text("Connect by address")
                }
            }
            if (ui.recent.isNotEmpty()) {
                item(key = "recent-title") { SectionTitle("Recent runs") }
                item(key = "recent") { Group { ui.recent.forEach { RecentRow(it) } } }
            }
            item(key = "device-title") { SectionTitle("This device") }
            item(key = "device") { DeviceCard() }
        }
    }
    if (ui.connection == "needsCode") {
        PairingSheet(
            studio = ui.studio?.name?.takeIf(String::isNotEmpty) ?: "Studio",
            problem = ui.message,
            onPair = actions.pair,
            onCancel = actions.cancelPairing,
        )
    }
    if (typing) {
        AddressDialog(
            onConnect = { address ->
                typing = false
                actions.connectTo(address)
            },
            onDismiss = { typing = false },
        )
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 8.dp, top = 12.dp, bottom = 2.dp),
    )
}

@Composable
private fun Group(content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(vertical = 6.dp)) { content() }
    }
}

@Composable
private fun ConnectionHero(ui: BridgeUi, actions: HomeActions) {
    val connected = ui.connection == "connected"
    ElevatedCard(
        shape = RoundedCornerShape(28.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            AnimatedContent(
                targetState = connected,
                transitionSpec = { fadeIn(tween(300)) togetherWith fadeOut(tween(200)) },
                label = "hero-art",
            ) { isConnected ->
                if (isConnected) ConnectedBadge() else Radar(busy = ui.connection == "connecting")
            }
            Spacer(Modifier.height(16.dp))
            val (title, body) = when (ui.connection) {
                "connected" -> "Connected" to "Press Run on device in Studio. The game opens here."
                "connecting" -> "Connecting…" to (ui.message ?: "Reaching Studio")
                "needsCode" -> "Pair with Studio" to "Type the code Studio shows."
                else -> "Looking for Studio" to
                    "Plug this phone into your computer with USB, or open Devices in Studio and let phones on your network in."
            }
            Text(title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(6.dp))
            Text(
                body,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            )
            AnimatedVisibility(
                visible = connected && ui.studio != null,
                enter = fadeIn() + expandVertically(),
                exit = fadeOut() + shrinkVertically(),
            ) {
                val studio = ui.studio
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Spacer(Modifier.height(16.dp))
                    StudioFacts(studio)
                    Spacer(Modifier.height(8.dp))
                    TextButton(onClick = actions.disconnect) {
                        Icon(Icons.Rounded.LinkOff, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Disconnect")
                    }
                }
            }
            val problem = ui.message
            if (!connected && ui.connection != "connecting" && ui.connection != "needsCode" && problem != null) {
                Spacer(Modifier.height(10.dp))
                Text(problem, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StudioFacts(studio: StudioEntry?) {
    if (studio == null) return
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
        AssistChip(
            onClick = {},
            label = { Text(studio.name, maxLines = 1) },
            leadingIcon = { Icon(Icons.Rounded.Computer, null, Modifier.size(AssistChipDefaults.IconSize)) },
        )
        if (studio.project.isNotEmpty()) {
            AssistChip(
                onClick = {},
                label = { Text(studio.project, maxLines = 1) },
                leadingIcon = { Icon(Icons.Rounded.SportsEsports, null, Modifier.size(AssistChipDefaults.IconSize)) },
            )
        }
        AssistChip(
            onClick = {},
            label = { Text(viaLabel(studio.via)) },
            leadingIcon = { Icon(viaIcon(studio.via), null, Modifier.size(AssistChipDefaults.IconSize)) },
        )
    }
}

@Composable
private fun ConnectedBadge() {
    Box(Modifier.size(120.dp), contentAlignment = Alignment.Center) {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.tertiaryContainer,
            modifier = Modifier.size(96.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    Icons.Rounded.CheckCircle,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onTertiaryContainer,
                    modifier = Modifier.size(52.dp),
                )
            }
        }
    }
}

@Composable
private fun Radar(busy: Boolean) {
    val pulse = rememberInfiniteTransition(label = "radar")
    val phase by pulse.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(if (busy) 1100 else 2400, easing = LinearEasing), RepeatMode.Restart),
        label = "radar-phase",
    )
    val ring = MaterialTheme.colorScheme.primary
    Box(Modifier.size(120.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val centre = Offset(size.width / 2, size.height / 2)
            val reach = size.minDimension / 2
            repeat(3) { index ->
                val t = (phase + index / 3f) % 1f
                drawCircle(
                    color = ring.copy(alpha = (1f - t) * 0.45f),
                    radius = reach * (0.35f + 0.65f * t),
                    center = centre,
                    style = Stroke(width = 3.dp.toPx() * (1f - t) + 1f),
                )
            }
        }
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.primaryContainer, modifier = Modifier.size(64.dp)) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    Icons.Rounded.PhoneAndroid,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    modifier = Modifier.size(32.dp),
                )
            }
        }
    }
}

@Composable
private fun RunCard(run: RunState) {
    ElevatedCard(shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Surface(shape = RoundedCornerShape(14.dp), color = MaterialTheme.colorScheme.secondaryContainer) {
                    Icon(
                        Icons.Rounded.PlayCircle,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.padding(10.dp).size(24.dp),
                    )
                }
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f)) {
                    Text(run.name.ifEmpty { "Game" }, style = MaterialTheme.typography.titleMedium)
                    Text(
                        when (run.state) {
                            "receiving" -> "Receiving from Studio" + (run.detail?.let { " · $it" } ?: "")
                            "starting" -> "Starting…"
                            "running" -> "Playing on this device"
                            else -> run.detail ?: run.state
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (run.state == "receiving" || run.state == "starting") {
                Spacer(Modifier.height(14.dp))
                val progress = run.progress
                if (progress != null && run.state == "receiving") {
                    LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth().clip(CircleShape))
                } else {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth().clip(CircleShape))
                }
            }
        }
    }
}

@Composable
private fun RecentRow(run: RunState) {
    ListItem(
        headlineContent = { Text(run.name.ifEmpty { "Game" }) },
        supportingContent = { Text(run.detail ?: "Ended") },
        leadingContent = { Icon(Icons.Rounded.History, contentDescription = null) },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
    )
}

private fun viaIcon(via: String): ImageVector = when (via) {
    "usb" -> Icons.Rounded.Usb
    "wifi" -> Icons.Rounded.Wifi
    "emulator" -> Icons.Rounded.ScreenshotMonitor
    else -> Icons.Rounded.Computer
}

private fun viaLabel(via: String): String = when (via) {
    "usb" -> "USB"
    "wifi" -> "Wi‑Fi"
    "emulator" -> "Emulator"
    else -> "Address"
}

@Composable
private fun StudioRow(studio: StudioEntry, onClick: () -> Unit, onForget: (() -> Unit)? = null) {
    var menu by remember { mutableStateOf(false) }
    ListItem(
        modifier = Modifier.clip(RoundedCornerShape(18.dp)).padding(horizontal = 4.dp),
        headlineContent = { Text(studio.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            val project = if (studio.project.isNotEmpty()) "${studio.project} · " else ""
            Text("$project${viaLabel(studio.via)} · ${studio.address}", maxLines = 1, overflow = TextOverflow.Ellipsis)
        },
        leadingContent = {
            Surface(shape = CircleShape, color = MaterialTheme.colorScheme.secondaryContainer) {
                Icon(
                    viaIcon(studio.via),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                    modifier = Modifier.padding(10.dp).size(22.dp),
                )
            }
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                FilledTonalButton(onClick = onClick) { Text(if (studio.paired) "Connect" else "Pair") }
                if (onForget != null) {
                    Box {
                        IconButton(onClick = { menu = true }) {
                            Icon(Icons.Rounded.MoreVert, contentDescription = "More")
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text("Forget this Studio") },
                                onClick = {
                                    menu = false
                                    onForget()
                                },
                            )
                        }
                    }
                }
            }
        },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
    )
}

@Composable
private fun AddressDialog(onConnect: (String) -> Unit, onDismiss: () -> Unit) {
    var address by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Rounded.Computer, contentDescription = null) },
        title = { Text("Connect by address") },
        text = {
            Column {
                Text(
                    "Studio shows its address under Devices when it lets phones on the network in.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                Spacer(Modifier.height(16.dp))
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it.trim() },
                    label = { Text("Address") },
                    placeholder = { Text("192.168.1.20:47460") },
                    singleLine = true,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val full = if (':' in address) address else "$address:47460"
                onConnect(full)
            }, enabled = address.isNotEmpty()) { Text("Connect") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}


@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DeviceCard() {
    val context = LocalContext.current
    val info = remember { DeviceIdentity.json(context) }
    Group {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.PhoneAndroid, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.width(12.dp))
                Column {
                    Text(info.optString("name"), style = MaterialTheme.typography.titleMedium)
                    Text(
                        "${info.optString("os")} · API ${Build.VERSION.SDK_INT}" +
                            if (info.optBoolean("emulator")) " · Emulator" else "",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Fact(Icons.Rounded.ScreenshotMonitor, "${info.optInt("screenWidth")} × ${info.optInt("screenHeight")}")
                Fact(Icons.Rounded.DeveloperBoard, info.optString("abi"))
                Fact(Icons.Rounded.Memory, "%.1f GB".format(info.optLong("memoryMb") / 1024.0))
            }
        }
    }
}

@Composable
private fun Fact(icon: ImageVector, text: String) {
    Surface(shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.surfaceContainerHighest) {
        Row(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.width(6.dp))
            Text(text, style = MaterialTheme.typography.labelMedium)
        }
    }
}
