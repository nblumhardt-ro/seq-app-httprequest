using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using Seq.Apps;
using Xunit;

namespace Seq.App.HttpRequest.Tests
{
    public class AppDefinitionTests
    {
        // Seq reads the packaged definition in place of the attributes on `HttpApp`, so the two need to agree.
        [Fact]
        public void DefinitionFileMatchesAppAttributes()
        {
            using var definition = JsonDocument.Parse(File.ReadAllText("Seq.App.HttpRequest.d.json"));
            var root = definition.RootElement;

            var app = typeof(HttpApp).GetCustomAttribute<SeqAppAttribute>()!;
            Assert.Equal(app.Name, root.GetProperty("name").GetString());
            Assert.Equal(app.Description, root.GetProperty("description").GetString());
            Assert.Equal(
                typeof(HttpApp).FullName,
                root.GetProperty("platform").GetProperty("hosted-dotnet").GetProperty("seqAppTypeName").GetString());

            var expected = typeof(HttpApp).GetProperties()
                .Select(property => (property, setting: property.GetCustomAttribute<SeqAppSettingAttribute>()))
                .Where(p => p.setting != null)
                .ToDictionary(p => p.property.Name, p => (p.property, setting: p.setting!));

            var settings = root.GetProperty("settings");
            Assert.Equal(expected.Keys.Order(), settings.EnumerateObject().Select(s => s.Name).Order());

            foreach (var (name, (property, setting)) in expected)
            {
                var actual = settings.GetProperty(name);
                string? Get(string key) => actual.TryGetProperty(key, out var value) ? value.GetString() : null;

                Assert.Equal(setting.DisplayName, Get("displayName"));
                Assert.Equal(setting.HelpText, Get("helpText"));
                Assert.Equal(setting.Syntax, Get("syntax"));
                Assert.Equal(setting.IsOptional, actual.TryGetProperty("isOptional", out var isOptional) && isOptional.GetBoolean());

                var inputType = property.PropertyType.IsEnum ? "select" :
                    setting.InputType == SettingInputType.Unspecified ? null :
                    JsonNamingPolicy.CamelCase.ConvertName(setting.InputType.ToString());
                Assert.Equal(inputType, Get("inputType"));

                if (property.PropertyType.IsEnum)
                {
                    Assert.Equal(
                        Enum.GetNames(property.PropertyType),
                        actual.GetProperty("allowedValues").EnumerateArray().Select(v => v.GetProperty("value").GetString()));
                }
            }
        }
    }
}
