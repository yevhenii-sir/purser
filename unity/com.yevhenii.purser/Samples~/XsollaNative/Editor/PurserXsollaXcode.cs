// Adds Xsolla's iOS SDK (XsollaMobileSDK) to the Xcode project as a Swift package, for PurserXsollaPayStation.mm.
// Adapted from XsollaSDKXcodePostProcess.cs of the Xsolla SDK for Unity
// (https://github.com/xsolla/xsolla-sdk-unity, Apache License 2.0, see NOTICE).
#if UNITY_IOS
using UnityEditor;
using UnityEditor.Callbacks;
using UnityEditor.iOS.Xcode;

namespace Purser.Samples.Editor
{
    internal static class PurserXsollaXcode
    {
        private const string PackageUrl = "https://github.com/xsolla/xsolla-sdk-ios";
        /// <summary>The version this sample was written against; Xcode takes the newest 3.15.x.</summary>
        private const string PackageVersion = "3.15.0";
        private const string PackageProduct = "XsollaMobileSDK";

        [PostProcessBuild(1)]
        public static void OnPostProcessBuild(BuildTarget target, string buildPath)
        {
            if (target != BuildTarget.iOS)
                return;
            var projectPath = PBXProject.GetPBXProjectPath(buildPath);
            var project = new PBXProject();
            project.ReadFromFile(projectPath);
            var package = project.AddRemotePackageReferenceAtVersionUpToNextMinor(PackageUrl, PackageVersion);
            project.AddRemotePackageFrameworkToProject(project.GetUnityMainTargetGuid(), PackageProduct, package, false);
            project.AddRemotePackageFrameworkToProject(project.GetUnityFrameworkTargetGuid(), PackageProduct, package, false);
            project.WriteToFile(projectPath);
        }
    }
}
#endif
