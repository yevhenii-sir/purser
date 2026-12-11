// Applies PurserXsollaFixManifest.gradle to the launcher module of the exported Gradle project (as the Xsolla SDK for
// Unity applies its fix-manifest.gradle; see NOTICE).
#if UNITY_ANDROID
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEditor.Android;
using UnityEngine;

namespace Purser.Samples.Editor
{
    internal sealed class PurserXsollaGradle : IPostGenerateGradleAndroidProject
    {
        private const string ScriptName = "PurserXsollaFixManifest";
        private const string CopiedName = "purser_xsolla_fix_manifest.gradle";
        private const string ApplyLine = "apply from: '" + CopiedName + "' // Purser: Xsolla native Pay Station";

        public int callbackOrder => 1000;

        public void OnPostGenerateGradleAndroidProject(string path)
        {
            var launcher = Path.GetFileName(path) == "unityLibrary" ? Path.Combine(path, "..", "launcher") : path;
            var gradleFile = Path.Combine(launcher, "build.gradle");
            var script = AssetDatabase.FindAssets(ScriptName)
                .Select(AssetDatabase.GUIDToAssetPath)
                .FirstOrDefault(p => p.EndsWith(ScriptName + ".gradle"));
            if (!File.Exists(gradleFile) || script == null)
            {
                Debug.LogWarning("[Purser] Xsolla: the launcher's build.gradle or " + ScriptName + ".gradle was not found; " +
                                 "the Pay Station redirect may show an app chooser.");
                return;
            }
            File.Copy(script, Path.Combine(launcher, CopiedName), true);
            var gradle = File.ReadAllText(gradleFile);
            if (!gradle.Contains(ApplyLine))
                File.WriteAllText(gradleFile, gradle.TrimEnd() + "\n\n" + ApplyLine + "\n");
        }
    }
}
#endif
